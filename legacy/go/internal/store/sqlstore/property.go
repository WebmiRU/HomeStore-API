package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"net"
	"reflect"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"modernc.org/sqlite"
)

var _ store.PropertyRepository = (*DB)(nil)

const propSelect = "SELECT p.id,p.user_id,p.title,p.type,p.group_id,p.unit_id,p.dictionary_id,p.created_at,p.updated_at,a.id,a.name,a.email,g.id,g.title,g.deleted_at,u.id,u.title_short,u.title_full,u.deleted_at,d.id,d.title,d.deleted_at,(SELECT count(*) FROM item_property v WHERE v.property_id=p.id) FROM property p JOIN \"user\" a ON a.id=p.user_id AND a.deleted_at IS NULL LEFT JOIN property_group g ON g.id=p.group_id AND g.user_id=p.user_id LEFT JOIN unit u ON u.id=p.unit_id AND u.user_id=p.user_id LEFT JOIN dictionary d ON d.id=p.dictionary_id AND d.user_id=p.user_id WHERE p.deleted_at IS NULL AND p.user_id="

func intPtr(n sql.NullInt64) *int64 {
	if !n.Valid {
		return nil
	}
	return &n.Int64
}
func scanProperty(s scanner) (store.Property, error) {
	var x store.Property
	var owner store.UserBrief
	var groupID, unitID, dictID, groupRow, unitRow, dictRow sql.NullInt64
	var groupTitle, unitShort, unitFull, dictTitle sql.NullString
	var created, updated, groupDeleted, unitDeleted, dictDeleted sql.NullTime
	var count int64
	err := s.Scan(&x.ID, &x.UserID, &x.Title, &x.Type, &groupID, &unitID, &dictID, &created, &updated, &owner.ID, &owner.Name, &owner.Email, &groupRow, &groupTitle, &groupDeleted, &unitRow, &unitShort, &unitFull, &unitDeleted, &dictRow, &dictTitle, &dictDeleted, &count)
	if errors.Is(err, sql.ErrNoRows) {
		return x, store.ErrNotFound
	}
	if err != nil {
		return x, err
	}
	x.User = &owner
	x.GroupID = intPtr(groupID)
	x.UnitID = intPtr(unitID)
	x.DictionaryID = intPtr(dictID)
	x.CreatedAt = timePtr(created)
	x.UpdatedAt = timePtr(updated)
	x.ValuesCount = &count
	if groupRow.Valid {
		x.Group = map[string]any{"id": groupRow.Int64, "title": groupTitle.String, "deleted": groupDeleted.Valid}
	}
	if unitRow.Valid {
		x.Unit = map[string]any{"id": unitRow.Int64, "title_short": unitShort.String, "title_full": unitFull.String, "deleted": unitDeleted.Valid}
	}
	if dictRow.Valid {
		x.Dictionary = map[string]any{"id": dictRow.Int64, "title": dictTitle.String, "deleted": dictDeleted.Valid}
	}
	return x, nil
}
func (d *DB) property(ctx context.Context, q queryer, owner, id int64, lock bool) (store.Property, error) {
	stmt := propSelect + d.Placeholder(1) + " AND p.id=" + d.Placeholder(2)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF p"
	}
	return scanProperty(q.QueryRowContext(ctx, stmt, owner, id))
}
func (d *DB) Property(ctx context.Context, owner, id int64) (store.Property, error) {
	return d.property(ctx, d.SQL, owner, id, false)
}
func (d *DB) Properties(ctx context.Context, owner, limit, offset int64) ([]store.Property, int64, error) {
	p := d.Placeholder
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM property WHERE user_id="+p(1)+" AND deleted_at IS NULL", owner).Scan(&total); err != nil {
		return nil, 0, err
	}
	q := propSelect + p(1) + " ORDER BY p.id"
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
	result := []store.Property{}
	for rows.Next() {
		x, err := scanProperty(rows)
		if err != nil {
			return nil, 0, err
		}
		if limit == 0 {
			x.User = nil
			x.ValuesCount = nil
		}
		result = append(result, x)
	}
	return result, total, rows.Err()
}
func propertyDuplicate(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" && pg.ConstraintName == "property_user_id_title_unique" {
		return store.ErrDuplicateProperty
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 && strings.Contains(err.Error(), "property.user_id, property.title") {
		return store.ErrDuplicateProperty
	}
	return err
}
func (d *DB) propertyRefs(ctx context.Context, tx *sql.Tx, owner int64, p store.PropertyPatch) error {
	for _, ref := range []struct {
		table, field string
		id           store.NullableID
	}{{"property_group", "group_id", p.Group}, {"unit", "unit_id", p.Unit}, {"dictionary", "dictionary_id", p.Dictionary}} {
		if !ref.id.Present || ref.id.Value == nil {
			continue
		}
		var n int64
		err := tx.QueryRowContext(ctx, "SELECT id FROM "+ref.table+" WHERE user_id="+d.Placeholder(1)+" AND id="+d.Placeholder(2), owner, *ref.id.Value).Scan(&n)
		if errors.Is(err, sql.ErrNoRows) {
			return &store.PropertyReferenceError{Field: ref.field}
		}
		if err != nil {
			return err
		}
	}
	return nil
}
func propSnapshot(x store.Property, deleted bool) map[string]any {
	m := map[string]any{"id": x.ID, "user_id": x.UserID, "title": x.Title, "type": x.Type, "group_id": x.GroupID, "unit_id": x.UnitID, "dictionary_id": x.DictionaryID, "created_at": dbTimestamp(x.CreatedAt), "updated_at": dbTimestamp(x.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) SaveProperty(ctx context.Context, owner, id int64, patch store.PropertyPatch, ip, agent string) (store.Property, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Property{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	var before store.Property
	if id != 0 {
		before, err = d.property(ctx, tx, owner, id, true)
		if err != nil {
			return before, err
		}
	}
	if err = d.propertyRefs(ctx, tx, owner, patch); err != nil {
		return before, err
	}
	x := before
	if patch.Title != nil {
		x.Title = *patch.Title
	}
	if patch.Type != nil {
		x.Type = *patch.Type
	}
	if patch.Group.Present {
		x.GroupID = patch.Group.Value
	}
	if patch.Unit.Present {
		x.UnitID = patch.Unit.Value
	}
	if patch.Dictionary.Present {
		x.DictionaryID = patch.Dictionary.Value
	}
	// Preserve the controller's actual usesUnit() semantics: only dictionary
	// type clears unit on type change; non-dictionary clears dictionary.
	if id != 0 && x.Type != before.Type {
		if x.Type == "dictionary" {
			x.UnitID = nil
		}
		if x.Type != "dictionary" {
			x.DictionaryID = nil
		}
	}
	now := nowSQL()
	if id == 0 {
		q := "INSERT INTO property(user_id,title,type,group_id,unit_id,dictionary_id,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + p(6) + "," + p(7) + "," + p(8) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, q, owner, x.Title, x.Type, x.GroupID, x.UnitID, x.DictionaryID, now, now).Scan(&id); err != nil {
			return x, propertyDuplicate(err)
		}
		x, err = d.property(ctx, tx, owner, id, false)
		if err != nil {
			return x, err
		}
		if err = d.propertyAudit(ctx, tx, "created", owner, id, ip, agent, map[string]any{"snapshot": propSnapshot(x, false)}); err != nil {
			return x, err
		}
		return x, tx.Commit()
	}
	changes := map[string]any{}
	for _, k := range []string{"title", "type", "group_id", "unit_id", "dictionary_id"} {
		a, b := propSnapshot(before, false)[k], propSnapshot(x, false)[k]
		if !reflect.DeepEqual(a, b) {
			changes[k] = []any{a, b}
		}
	}
	if len(changes) == 0 {
		return before, tx.Commit()
	}
	q := "UPDATE property SET title=" + p(1) + ",type=" + p(2) + ",group_id=" + p(3) + ",unit_id=" + p(4) + ",dictionary_id=" + p(5) + ",updated_at=" + p(6) + " WHERE user_id=" + p(7) + " AND id=" + p(8) + " AND deleted_at IS NULL"
	if _, err = tx.ExecContext(ctx, q, x.Title, x.Type, x.GroupID, x.UnitID, x.DictionaryID, now, owner, id); err != nil {
		return before, propertyDuplicate(err)
	}
	x, err = d.property(ctx, tx, owner, id, false)
	if err != nil {
		return x, err
	}
	if dbTimestamp(before.UpdatedAt) != dbTimestamp(x.UpdatedAt) {
		changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(x.UpdatedAt)}
	}
	if err = d.propertyAudit(ctx, tx, "updated", owner, id, ip, agent, map[string]any{"changes": changes}); err != nil {
		return x, err
	}
	return x, tx.Commit()
}
func (d *DB) DeleteProperty(ctx context.Context, owner, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	x, err := d.property(ctx, tx, owner, id, true)
	if err != nil {
		return err
	}
	p := d.Placeholder
	now := nowSQL()
	if _, err = tx.ExecContext(ctx, "UPDATE property SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE user_id="+p(3)+" AND id="+p(4)+" AND deleted_at IS NULL", now, now, owner, id); err != nil {
		return err
	}
	if err = d.propertyAudit(ctx, tx, "deleted", owner, id, ip, agent, map[string]any{"snapshot": propSnapshot(x, true)}); err != nil {
		return err
	}
	return tx.Commit()
}
func (d *DB) propertyAudit(ctx context.Context, tx *sql.Tx, action string, owner, id int64, ip, agent string, payload map[string]any) error {
	payload["entity_type"] = "property"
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
	q := "INSERT INTO audit_log(actor_id,owner_id,property_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, q, owner, owner, id, "property."+action, string(data), address, agent)
	return err
}
