package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"net"
	"strings"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
)

var _ store.UnitRepository = (*DB)(nil)

type queryer interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
}
type scanner interface{ Scan(...any) error }

const detailSelect = "SELECT u.id,u.user_id,u.title_short,u.title_full,(SELECT count(*) FROM property p WHERE p.unit_id=u.id AND p.user_id=u.user_id AND p.deleted_at IS NULL),u.created_at,u.updated_at,a.id,a.name,a.email FROM unit u JOIN \"user\" a ON a.id=u.user_id WHERE u.deleted_at IS NULL AND a.deleted_at IS NULL AND u.user_id="

func scanUnit(s scanner) (store.UnitDetail, error) {
	var u store.UnitDetail
	var created, updated sql.NullTime
	err := s.Scan(&u.ID, &u.UserID, &u.TitleShort, &u.TitleFull, &u.PropertiesCount, &created, &updated, &u.User.ID, &u.User.Name, &u.User.Email)
	if errors.Is(err, sql.ErrNoRows) {
		return u, store.ErrNotFound
	}
	if err != nil {
		return u, err
	}
	if created.Valid {
		x := store.LaravelTime(created.Time)
		u.CreatedAt = &x
	}
	if updated.Valid {
		x := store.LaravelTime(updated.Time)
		u.UpdatedAt = &x
	}
	return u, nil
}
func (d *DB) unit(ctx context.Context, q queryer, owner, id int64, lock bool) (store.UnitDetail, error) {
	p := d.Placeholder
	stmt := detailSelect + p(1) + " AND u.id=" + p(2)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF u"
	}
	return scanUnit(q.QueryRowContext(ctx, stmt, owner, id))
}
func (d *DB) UnitDetail(ctx context.Context, owner, id int64) (store.UnitDetail, error) {
	return d.unit(ctx, d.SQL, owner, id, false)
}
func (d *DB) UnitDetails(ctx context.Context, owner, limit, offset int64) ([]store.UnitDetail, int64, error) {
	p := d.Placeholder
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM unit WHERE deleted_at IS NULL AND user_id="+p(1), owner).Scan(&total); err != nil {
		return nil, 0, err
	}
	rows, err := d.SQL.QueryContext(ctx, detailSelect+p(1)+" ORDER BY u.id LIMIT "+p(2)+" OFFSET "+p(3), owner, limit, offset)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := make([]store.UnitDetail, 0)
	for rows.Next() {
		u, err := scanUnit(rows)
		if err != nil {
			return nil, 0, err
		}
		result = append(result, u)
	}
	return result, total, rows.Err()
}
func duplicateUnit(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" && pg.ConstraintName == "unit_user_id_title_short_unique" {
		return store.ErrDuplicateUnit
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 && strings.Contains(err.Error(), "unit.user_id, unit.title_short") {
		return store.ErrDuplicateUnit
	}
	return err
}
func dbTimestamp(s *string) any {
	if s == nil {
		return nil
	}
	t, err := time.Parse(time.RFC3339Nano, *s)
	if err != nil {
		return *s
	}
	return t.UTC().Format("2006-01-02 15:04:05")
}
func snapshot(u store.UnitDetail, deletedField bool) map[string]any {
	m := map[string]any{"id": u.ID, "user_id": u.UserID, "title_short": u.TitleShort, "title_full": u.TitleFull, "created_at": dbTimestamp(u.CreatedAt), "updated_at": dbTimestamp(u.UpdatedAt)}
	if deletedField {
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) SaveUnit(ctx context.Context, owner, id int64, patch store.UnitPatch, ip, agent string) (store.UnitDetail, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.UnitDetail{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	now := time.Now().UTC().Truncate(time.Second).Format("2006-01-02 15:04:05")
	if id == 0 {
		if patch.Short == nil || patch.Full == nil {
			return store.UnitDetail{}, errors.New("missing unit fields")
		}
		q := "INSERT INTO unit (user_id,title_short,title_full,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, q, owner, *patch.Short, *patch.Full, now, now).Scan(&id); err != nil {
			return store.UnitDetail{}, duplicateUnit(err)
		}
		u, err := d.unit(ctx, tx, owner, id, false)
		if err != nil {
			return u, err
		}
		if err = d.unitAudit(ctx, tx, "unit.created", owner, id, ip, agent, map[string]any{"snapshot": snapshot(u, false)}); err != nil {
			return u, err
		}
		return u, tx.Commit()
	}
	before, err := d.unit(ctx, tx, owner, id, true)
	if err != nil {
		return before, err
	}
	short, full := before.TitleShort, before.TitleFull
	changes := map[string]any{}
	if patch.Short != nil && *patch.Short != short {
		changes["title_short"] = []any{short, *patch.Short}
		short = *patch.Short
	}
	if patch.Full != nil && *patch.Full != full {
		changes["title_full"] = []any{full, *patch.Full}
		full = *patch.Full
	}
	if len(changes) == 0 {
		return before, tx.Commit()
	}
	q := "UPDATE unit SET title_short=" + p(1) + ",title_full=" + p(2) + ",updated_at=" + p(3) + " WHERE user_id=" + p(4) + " AND id=" + p(5) + " AND deleted_at IS NULL"
	if _, err = tx.ExecContext(ctx, q, short, full, now, owner, id); err != nil {
		return before, duplicateUnit(err)
	}
	after, err := d.unit(ctx, tx, owner, id, false)
	if err != nil {
		return after, err
	}
	if dbTimestamp(before.UpdatedAt) != dbTimestamp(after.UpdatedAt) {
		changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(after.UpdatedAt)}
	}
	if err = d.unitAudit(ctx, tx, "unit.updated", owner, id, ip, agent, map[string]any{"changes": changes}); err != nil {
		return after, err
	}
	return after, tx.Commit()
}
func (d *DB) DeleteUnit(ctx context.Context, owner, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	u, err := d.unit(ctx, tx, owner, id, true)
	if err != nil {
		return err
	}
	now := time.Now().UTC().Truncate(time.Second).Format("2006-01-02 15:04:05")
	p := d.Placeholder
	q := "UPDATE unit SET deleted_at=" + p(1) + ",updated_at=" + p(2) + " WHERE user_id=" + p(3) + " AND id=" + p(4) + " AND deleted_at IS NULL"
	if _, err = tx.ExecContext(ctx, q, now, now, owner, id); err != nil {
		return err
	}
	if err = d.unitAudit(ctx, tx, "unit.deleted", owner, id, ip, agent, map[string]any{"snapshot": snapshot(u, true)}); err != nil {
		return err
	}
	return tx.Commit()
}
func (d *DB) unitAudit(ctx context.Context, tx *sql.Tx, action string, owner, id int64, ip, agent string, payload map[string]any) error {
	payload["entity_type"] = "unit"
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
	q := "INSERT INTO audit_log (actor_id,owner_id,unit_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, q, owner, owner, id, action, string(data), address, agent)
	return err
}
