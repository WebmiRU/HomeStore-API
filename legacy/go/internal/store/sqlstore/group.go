package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
	"net"
	"strings"
	"time"
)

var _ store.GroupRepository = (*DB)(nil)

const groupSelect = "SELECT g.id,g.user_id,g.title,(SELECT count(*) FROM property p WHERE p.group_id=g.id AND p.user_id=g.user_id AND p.deleted_at IS NULL),g.created_at,g.updated_at,a.id,a.name,a.email FROM property_group g JOIN \"user\" a ON a.id=g.user_id WHERE g.deleted_at IS NULL AND a.deleted_at IS NULL AND g.user_id="

func scanGroup(s scanner) (store.PropertyGroup, error) {
	var g store.PropertyGroup
	var created, updated sql.NullTime
	var u store.UserBrief
	var count int64
	err := s.Scan(&g.ID, &g.UserID, &g.Title, &count, &created, &updated, &u.ID, &u.Name, &u.Email)
	if errors.Is(err, sql.ErrNoRows) {
		return g, store.ErrNotFound
	}
	if err != nil {
		return g, err
	}
	g.User = &u
	g.PropertiesCount = &count
	if created.Valid {
		x := store.LaravelTime(created.Time)
		g.CreatedAt = &x
	}
	if updated.Valid {
		x := store.LaravelTime(updated.Time)
		g.UpdatedAt = &x
	}
	return g, nil
}
func (d *DB) group(ctx context.Context, q queryer, owner, id int64, lock bool) (store.PropertyGroup, error) {
	stmt := groupSelect + d.Placeholder(1) + " AND g.id=" + d.Placeholder(2)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF g"
	}
	return scanGroup(q.QueryRowContext(ctx, stmt, owner, id))
}
func (d *DB) Group(ctx context.Context, owner, id int64) (store.PropertyGroup, error) {
	return d.group(ctx, d.SQL, owner, id, false)
}
func (d *DB) Groups(ctx context.Context, owner, limit, offset int64) ([]store.PropertyGroup, int64, error) {
	p := d.Placeholder
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM property_group WHERE user_id="+p(1)+" AND deleted_at IS NULL", owner).Scan(&total); err != nil {
		return nil, 0, err
	}
	q := groupSelect + p(1) + " ORDER BY g.id"
	args := []any{owner}
	if limit > 0 {
		q += " LIMIT " + p(2) + " OFFSET " + p(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.PropertyGroup{}
	for rows.Next() {
		g, err := scanGroup(rows)
		if err != nil {
			return nil, 0, err
		}
		if limit == 0 {
			g.User = nil
		}
		result = append(result, g)
	}
	return result, total, rows.Err()
}
func duplicateGroup(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" && pg.ConstraintName == "property_group_user_id_title_unique" {
		return store.ErrDuplicateGroup
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 && strings.Contains(err.Error(), "property_group.user_id, property_group.title") {
		return store.ErrDuplicateGroup
	}
	return err
}
func groupSnapshot(g store.PropertyGroup, deleted bool) map[string]any {
	m := map[string]any{"id": g.ID, "user_id": g.UserID, "title": g.Title, "created_at": dbTimestamp(g.CreatedAt), "updated_at": dbTimestamp(g.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) SaveGroup(ctx context.Context, owner, id int64, title *string, ip, agent string) (store.PropertyGroup, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.PropertyGroup{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	now := time.Now().UTC().Truncate(time.Second).Format("2006-01-02 15:04:05")
	if id == 0 {
		if title == nil {
			return store.PropertyGroup{}, errors.New("missing group title")
		}
		q := "INSERT INTO property_group(user_id,title,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, q, owner, *title, now, now).Scan(&id); err != nil {
			return store.PropertyGroup{}, duplicateGroup(err)
		}
		g, err := d.group(ctx, tx, owner, id, false)
		if err != nil {
			return g, err
		}
		if err = d.groupAudit(ctx, tx, "property_group.created", owner, id, ip, agent, map[string]any{"snapshot": groupSnapshot(g, false)}); err != nil {
			return g, err
		}
		return g, tx.Commit()
	}
	before, err := d.group(ctx, tx, owner, id, true)
	if err != nil {
		return before, err
	}
	if title == nil || *title == before.Title {
		return before, tx.Commit()
	}
	q := "UPDATE property_group SET title=" + p(1) + ",updated_at=" + p(2) + " WHERE user_id=" + p(3) + " AND id=" + p(4) + " AND deleted_at IS NULL"
	if _, err = tx.ExecContext(ctx, q, *title, now, owner, id); err != nil {
		return before, duplicateGroup(err)
	}
	after, err := d.group(ctx, tx, owner, id, false)
	if err != nil {
		return after, err
	}
	changes := map[string]any{"title": []any{before.Title, after.Title}}
	if dbTimestamp(before.UpdatedAt) != dbTimestamp(after.UpdatedAt) {
		changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(after.UpdatedAt)}
	}
	if err = d.groupAudit(ctx, tx, "property_group.updated", owner, id, ip, agent, map[string]any{"changes": changes}); err != nil {
		return after, err
	}
	return after, tx.Commit()
}
func (d *DB) DeleteGroup(ctx context.Context, owner, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	g, err := d.group(ctx, tx, owner, id, true)
	if err != nil {
		return err
	}
	now := time.Now().UTC().Truncate(time.Second).Format("2006-01-02 15:04:05")
	p := d.Placeholder
	if _, err = tx.ExecContext(ctx, "UPDATE property_group SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE user_id="+p(3)+" AND id="+p(4)+" AND deleted_at IS NULL", now, now, owner, id); err != nil {
		return err
	}
	if err = d.groupAudit(ctx, tx, "property_group.deleted", owner, id, ip, agent, map[string]any{"snapshot": groupSnapshot(g, true)}); err != nil {
		return err
	}
	return tx.Commit()
}
func (d *DB) groupAudit(ctx context.Context, tx *sql.Tx, action string, owner, id int64, ip, agent string, payload map[string]any) error {
	payload["entity_type"] = "property_group"
	payload["entity_id"] = id
	data, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	var address any
	if net.ParseIP(ip) != nil {
		address = ip
	}
	r := []rune(agent)
	if len(r) > 512 {
		agent = string(r[:512])
	}
	p := d.Placeholder
	ipParam := p(6)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	q := "INSERT INTO audit_log(actor_id,owner_id,property_group_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, q, owner, owner, id, action, string(data), address, agent)
	return err
}
