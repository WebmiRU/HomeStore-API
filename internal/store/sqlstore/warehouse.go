package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"reflect"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.WarehouseRepository = (*DB)(nil)
var _ store.AccessRepository = (*DB)(nil)

func stringPtr(s sql.NullString) *string {
	if !s.Valid {
		return nil
	}
	return &s.String
}
func (d *DB) visibleWarehouse(alias string, n int) string {
	p := d.Placeholder
	// SQLite uses a numbered parameter so repeated references bind once.
	param := p(n)
	if d.dialect == store.SQLite {
		param = fmt.Sprintf("?%d", n)
	}
	view := "g.rights @> '[\"view\"]'::jsonb"
	if d.dialect == store.SQLite {
		view = "EXISTS(SELECT 1 FROM json_each(g.rights) j WHERE j.value='view')"
	}
	return "(" + alias + ".user_id=" + param + " OR EXISTS(SELECT 1 FROM access_grant g WHERE g.user_id=" + param + " AND g.entity_type='warehouse' AND g.owner_id=" + alias + ".user_id AND (g.entity_id IS NULL OR g.entity_id=" + alias + ".id) AND " + view + "))"
}
func (d *DB) rightsForWarehouse(ctx context.Context, q rowQuerier, actor, id int64, owner *int64) ([]string, error) {
	if owner != nil && *owner == actor {
		return store.FullRights(), nil
	}
	p := d.Placeholder
	rows, err := q.QueryContext(ctx, "SELECT rights FROM access_grant WHERE user_id="+p(1)+" AND entity_type='warehouse' AND owner_id="+p(2)+" AND (entity_id IS NULL OR entity_id="+p(3)+") ORDER BY id", actor, owner, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []string{}
	for rows.Next() {
		var raw string
		if err = rows.Scan(&raw); err != nil {
			return nil, err
		}
		var rights []string
		if err = json.Unmarshal([]byte(raw), &rights); err != nil {
			return nil, err
		}
		for _, r := range rights {
			if !slices.Contains(result, r) {
				result = append(result, r)
			}
		}
	}
	return result, rows.Err()
}

const whSelect = "SELECT w.id,w.title,w.user_id,w.created_at,w.updated_at,a.id,a.name,a.email FROM warehouse w LEFT JOIN \"user\" a ON a.id=w.user_id AND a.deleted_at IS NULL WHERE w.deleted_at IS NULL"

func scanWarehouse(s scanner) (store.Warehouse, error) {
	var w store.Warehouse
	var owner, userID sql.NullInt64
	var name, email sql.NullString
	var created, updated sql.NullTime
	err := s.Scan(&w.ID, &w.Title, &owner, &created, &updated, &userID, &name, &email)
	if errors.Is(err, sql.ErrNoRows) {
		return w, store.ErrNotFound
	}
	if err != nil {
		return w, err
	}
	w.UserID = intPtr(owner)
	w.CreatedAt = timePtr(created)
	w.UpdatedAt = timePtr(updated)
	if userID.Valid {
		w.User = &store.UserBrief{ID: userID.Int64, Name: name.String, Email: email.String}
	}
	return w, nil
}
func (d *DB) warehouse(ctx context.Context, q queryer, actor, id int64, lock, visible bool) (store.Warehouse, error) {
	stmt := whSelect + " AND w.id=" + d.Placeholder(1)
	args := []any{id}
	if visible {
		stmt += " AND " + d.visibleWarehouse("w", 2)
		args = append(args, actor)
		// In SQLite the ID placeholder also has to be numbered.
		if d.dialect == store.SQLite {
			stmt = strings.Replace(stmt, "w.id=?", "w.id=?1", 1)
		}
	}
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF w"
	}
	return scanWarehouse(q.QueryRowContext(ctx, stmt, args...))
}
func imageURL(path string) string {
	if path == "" {
		return ""
	}
	return "/files/" + strings.TrimLeft(path, "/")
}
func (d *DB) imagesFor(ctx context.Context, q rowQuerier, entity string, id int64) ([]store.Image, error) {
	if !slices.Contains([]string{"warehouse", "store", "item", "category"}, entity) {
		return nil, errors.New("invalid image entity")
	}
	stmt := "SELECT i.id,COALESCE(i.path,''),COALESCE(i.sha256,''),i.original_name,i.mime,i.width,i.height,i.size,p.alt,p.weight,i.created_at FROM image i JOIN image_m2m_" + entity + " p ON p.image_id=i.id WHERE p." + entity + "_id=" + d.Placeholder(1) + " ORDER BY p.weight,p.id"
	rows, err := q.QueryContext(ctx, stmt, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []store.Image{}
	for rows.Next() {
		var x store.Image
		var path string
		var original, mime, alt sql.NullString
		var width, height, size, weight sql.NullInt64
		var created sql.NullTime
		if err = rows.Scan(&x.ID, &path, &x.SHA256, &original, &mime, &width, &height, &size, &alt, &weight, &created); err != nil {
			return nil, err
		}
		x.URL = imageURL(path)
		x.OriginalName = stringPtr(original)
		x.MIME = stringPtr(mime)
		x.Width = intPtr(width)
		x.Height = intPtr(height)
		x.Size = intPtr(size)
		x.Alt = stringPtr(alt)
		x.Weight = intPtr(weight)
		x.CreatedAt = timePtr(created)
		if width.Valid && height.Valid && mime.String != "image/svg+xml" {
			x.Thumbs = map[string]int64{"cover": min(width.Int64, height.Int64), "contain": max(width.Int64, height.Int64)}
		}
		out = append(out, x)
	}
	return out, rows.Err()
}
func (d *DB) hydrateWarehouse(ctx context.Context, q rowQuerier, actor int64, w store.Warehouse) (store.Warehouse, error) {
	var err error
	w.Rights, err = d.rightsForWarehouse(ctx, q, actor, w.ID, w.UserID)
	if err != nil {
		return w, err
	}
	w.IsOwner = w.UserID != nil && *w.UserID == actor
	w.CanCreate = slices.Contains(w.Rights, "create")
	w.Images, err = d.imagesFor(ctx, q, "warehouse", w.ID)
	return w, err
}
func (d *DB) Warehouse(ctx context.Context, actor, id int64) (store.Warehouse, error) {
	w, err := d.warehouse(ctx, d.SQL, actor, id, false, true)
	if err != nil {
		return w, err
	}
	return d.hydrateWarehouse(ctx, d.SQL, actor, w)
}
func (d *DB) Warehouses(ctx context.Context, actor, limit, offset int64) ([]store.Warehouse, int64, error) {
	p := d.Placeholder
	visible := d.visibleWarehouse("w", 1)
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM warehouse w WHERE w.deleted_at IS NULL AND "+visible, actor).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := whSelect + " AND " + visible + " ORDER BY w.id DESC"
	args := []any{actor}
	if limit > 0 {
		stmt += " LIMIT " + p(2) + " OFFSET " + p(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	out := []store.Warehouse{}
	for rows.Next() {
		w, err := scanWarehouse(rows)
		if err != nil {
			return nil, 0, err
		}
		out = append(out, w)
	}
	if err = rows.Err(); err != nil {
		return nil, 0, err
	}
	rows.Close()
	for i := range out {
		out[i], err = d.hydrateWarehouse(ctx, d.SQL, actor, out[i])
		if err != nil {
			return nil, 0, err
		}
	}
	return out, total, nil
}
func (d *DB) attachImages(ctx context.Context, tx *sql.Tx, entity string, id int64, images []store.ImageAttach) error {
	if !slices.Contains([]string{"warehouse", "store", "item", "category"}, entity) {
		return errors.New("invalid image entity")
	}
	p := d.Placeholder
	table := "image_m2m_" + entity
	key := entity + "_id"
	for _, x := range images {
		var n int64
		err := tx.QueryRowContext(ctx, "SELECT id FROM image WHERE id="+p(1), x.ID).Scan(&n)
		if errors.Is(err, sql.ErrNoRows) {
			return &store.ReferenceError{Field: "images", ID: x.ID}
		}
		if err != nil {
			return err
		}
		err = tx.QueryRowContext(ctx, "SELECT count(*) FROM "+table+" WHERE "+key+"="+p(1)+" AND image_id="+p(2), id, x.ID).Scan(&n)
		if err != nil {
			return err
		}
		if n != 0 {
			continue
		}
		if err = tx.QueryRowContext(ctx, "SELECT COALESCE(max(weight),0)+1 FROM "+table+" WHERE "+key+"="+p(1), id).Scan(&n); err != nil {
			return err
		}
		stmt := "INSERT INTO " + table + " (" + key + ",image_id,alt,weight,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"
		if _, err = tx.ExecContext(ctx, stmt, id, x.ID, x.Alt, n); err != nil {
			return err
		}
	}
	return nil
}
func (d *DB) existsUser(ctx context.Context, q queryer, id int64) error {
	var n int64
	err := q.QueryRowContext(ctx, "SELECT id FROM \"user\" WHERE id="+d.Placeholder(1)+" AND deleted_at IS NULL", id).Scan(&n)
	if errors.Is(err, sql.ErrNoRows) {
		return &store.ReferenceError{Field: "user_id", ID: id}
	}
	return err
}
func warehouseSnapshot(w store.Warehouse, deleted bool) map[string]any {
	m := map[string]any{"id": w.ID, "title": w.Title, "user_id": w.UserID, "created_at": dbTimestamp(w.CreatedAt), "updated_at": dbTimestamp(w.UpdatedAt)}
	if deleted {
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) entityAudit(ctx context.Context, tx *sql.Tx, entity, action string, actor int64, owner *int64, id int64, ip, agent string, payload map[string]any) error {
	if !slices.Contains([]string{"warehouse", "access_grant", "store", "item", "category", "vendor", "label_preset", "label_list"}, entity) {
		return errors.New("invalid audit entity")
	}
	payload["entity_type"] = entity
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
	stmt := "INSERT INTO audit_log(actor_id,owner_id," + entity + "_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, stmt, actor, owner, id, entity+"."+action, string(data), address, agent)
	return err
}
func (d *DB) SaveWarehouse(ctx context.Context, actor, id int64, patch store.WarehousePatch, ip, agent string) (store.Warehouse, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Warehouse{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	now := nowSQL()
	if patch.UserID != nil {
		if err = d.existsUser(ctx, tx, *patch.UserID); err != nil {
			return store.Warehouse{}, err
		}
	}
	if id == 0 {
		if patch.Title == nil || patch.UserID == nil {
			return store.Warehouse{}, errors.New("missing warehouse fields")
		}
		stmt := "INSERT INTO warehouse(title,user_id,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, stmt, *patch.Title, *patch.UserID, now, now).Scan(&id); err != nil {
			return store.Warehouse{}, err
		}
		x, err := d.warehouse(ctx, tx, actor, id, false, false)
		if err != nil {
			return x, err
		}
		if err = d.entityAudit(ctx, tx, "warehouse", "created", actor, x.UserID, id, ip, agent, map[string]any{"snapshot": warehouseSnapshot(x, false)}); err != nil {
			return x, err
		}
		if err = d.attachImages(ctx, tx, "warehouse", id, patch.Images); err != nil {
			return x, err
		}
		x, err = d.hydrateWarehouse(ctx, tx, actor, x)
		if err != nil {
			return x, err
		}
		return x, tx.Commit()
	}
	before, err := d.warehouse(ctx, tx, actor, id, true, true)
	if err != nil {
		return before, err
	}
	rights, err := d.rightsForWarehouse(ctx, tx, actor, id, before.UserID)
	if err != nil {
		return before, err
	}
	if !slices.Contains(rights, "edit") {
		return before, store.ErrForbidden
	}
	x := before
	if patch.Title != nil {
		x.Title = *patch.Title
	}
	if patch.UserID != nil && !reflect.DeepEqual(patch.UserID, before.UserID) {
		// Sharing edit rights must not grant ownership transfer.
		if before.UserID == nil || *before.UserID != actor {
			return before, store.ErrForbidden
		}
		x.UserID = patch.UserID
	}
	changes := map[string]any{}
	if x.Title != before.Title {
		changes["title"] = []any{before.Title, x.Title}
	}
	if !reflect.DeepEqual(x.UserID, before.UserID) {
		changes["user_id"] = []any{before.UserID, x.UserID}
	}
	if len(changes) > 0 {
		stmt := "UPDATE warehouse SET title=" + p(1) + ",user_id=" + p(2) + ",updated_at=" + p(3) + " WHERE id=" + p(4)
		if _, err = tx.ExecContext(ctx, stmt, x.Title, x.UserID, now, id); err != nil {
			return x, err
		}
		x, err = d.warehouse(ctx, tx, actor, id, false, false)
		if err != nil {
			return x, err
		}
		if dbTimestamp(before.UpdatedAt) != dbTimestamp(x.UpdatedAt) {
			changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(x.UpdatedAt)}
		}
		if err = d.entityAudit(ctx, tx, "warehouse", "updated", actor, x.UserID, id, ip, agent, map[string]any{"changes": changes}); err != nil {
			return x, err
		}
	}
	x, err = d.hydrateWarehouse(ctx, tx, actor, x)
	if err != nil {
		return x, err
	}
	return x, tx.Commit()
}
func (d *DB) DeleteWarehouse(ctx context.Context, actor, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	w, err := d.warehouse(ctx, tx, actor, id, true, true)
	if err != nil {
		return err
	}
	rights, err := d.rightsForWarehouse(ctx, tx, actor, id, w.UserID)
	if err != nil {
		return err
	}
	if !slices.Contains(rights, "delete") {
		return store.ErrForbidden
	}
	now := nowSQL()
	p := d.Placeholder
	if _, err = tx.ExecContext(ctx, "UPDATE warehouse SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3), now, now, id); err != nil {
		return err
	}
	if err = d.entityAudit(ctx, tx, "warehouse", "deleted", actor, w.UserID, id, ip, agent, map[string]any{"snapshot": warehouseSnapshot(w, true)}); err != nil {
		return err
	}
	return tx.Commit()
}

const grantSelect = "SELECT g.id,g.owner_id,g.user_id,g.entity_type,g.entity_id,g.rights,g.created_at,g.updated_at,w.id,w.title,u.id,u.name,u.email FROM access_grant g LEFT JOIN warehouse w ON w.id=g.entity_id AND g.entity_type='warehouse' AND w.deleted_at IS NULL LEFT JOIN \"user\" u ON u.id=g.user_id AND u.deleted_at IS NULL WHERE "

func scanGrant(s scanner) (store.Grant, error) {
	var g store.Grant
	var entity, warehouse, user sql.NullInt64
	var title, name, email sql.NullString
	var created, updated sql.NullTime
	var raw string
	err := s.Scan(&g.ID, &g.OwnerID, &g.UserID, &g.EntityType, &entity, &raw, &created, &updated, &warehouse, &title, &user, &name, &email)
	if errors.Is(err, sql.ErrNoRows) {
		return g, store.ErrNotFound
	}
	if err != nil {
		return g, err
	}
	g.EntityID = intPtr(entity)
	g.CreatedAt = timePtr(created)
	g.UpdatedAt = timePtr(updated)
	g.Rights = []string{}
	if err = json.Unmarshal([]byte(raw), &g.Rights); err != nil {
		return g, err
	}
	if g.Rights == nil {
		g.Rights = []string{}
	}
	if warehouse.Valid {
		g.Warehouse = map[string]any{"id": warehouse.Int64, "title": title.String}
	}
	if user.Valid {
		g.User = &store.UserBrief{ID: user.Int64, Name: name.String, Email: email.String}
	}
	return g, nil
}
func (d *DB) grant(ctx context.Context, q queryer, id int64, lock bool) (store.Grant, error) {
	stmt := grantSelect + "g.id=" + d.Placeholder(1)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF g"
	}
	return scanGrant(q.QueryRowContext(ctx, stmt, id))
}
func (d *DB) Grants(ctx context.Context, actor, warehouse int64) ([]store.Grant, error) {
	if warehouse > 0 {
		w, err := d.warehouse(ctx, d.SQL, actor, warehouse, false, true)
		if err != nil {
			return nil, err
		}
		if w.UserID == nil || *w.UserID != actor {
			return nil, store.ErrForbidden
		}
	}
	p := d.Placeholder
	stmt := grantSelect + "g.owner_id=" + p(1) + " AND NOT EXISTS(SELECT 1 FROM warehouse dw WHERE dw.id=g.entity_id AND g.entity_type='warehouse' AND dw.deleted_at IS NOT NULL)"
	args := []any{actor}
	if warehouse > 0 {
		stmt += " AND g.entity_type='warehouse' AND g.entity_id=" + p(2)
		args = append(args, warehouse)
	}
	stmt += " ORDER BY g.id DESC"
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []store.Grant{}
	for rows.Next() {
		g, err := scanGrant(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, g)
	}
	return out, rows.Err()
}
func grantSnapshot(g store.Grant) map[string]any {
	return map[string]any{"id": g.ID, "owner_id": g.OwnerID, "user_id": g.UserID, "entity_type": g.EntityType, "entity_id": g.EntityID, "rights": g.Rights, "created_at": dbTimestamp(g.CreatedAt), "updated_at": dbTimestamp(g.UpdatedAt)}
}
func (d *DB) SaveGrant(ctx context.Context, actor, id, warehouse, user int64, rights []string, ip, agent string) (store.Grant, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Grant{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	now := nowSQL()
	var before store.Grant
	if id == 0 {
		if actor == user {
			return before, store.ErrSelfGrant
		}
		if err = d.existsUser(ctx, tx, user); err != nil {
			return before, err
		}
		w, err := d.warehouse(ctx, tx, actor, warehouse, true, false)
		if err != nil {
			return before, err
		}
		if w.UserID == nil || *w.UserID != actor {
			return before, store.ErrForbidden
		}
		stmt := grantSelect + "g.owner_id=" + p(1) + " AND g.user_id=" + p(2) + " AND g.entity_type='warehouse' AND g.entity_id=" + p(3)
		before, err = scanGrant(tx.QueryRowContext(ctx, stmt, actor, user, warehouse))
		if err == nil {
			id = before.ID
			rights = append(append([]string{}, before.Rights...), rights...)
		} else if !errors.Is(err, store.ErrNotFound) {
			return before, err
		}
	} else {
		before, err = d.grant(ctx, tx, id, true)
		if err != nil {
			return before, err
		}
		if before.OwnerID != actor {
			return before, store.ErrForbidden
		}
	}
	rights = store.NormalizeRights(rights)
	raw, err := json.Marshal(rights)
	if err != nil {
		return before, err
	}
	if id == 0 {
		stmt := "INSERT INTO access_grant(owner_id,user_id,entity_type,entity_id,rights,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + ",'warehouse'," + p(3) + "," + p(4) + "," + p(5) + "," + p(6) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, stmt, actor, user, warehouse, string(raw), now, now).Scan(&id); err != nil {
			return before, err
		}
		g, err := d.grant(ctx, tx, id, false)
		if err != nil {
			return g, err
		}
		if err = d.entityAudit(ctx, tx, "access_grant", "created", actor, &actor, id, ip, agent, map[string]any{"snapshot": grantSnapshot(g)}); err != nil {
			return g, err
		}
		return g, tx.Commit()
	}
	if slices.Equal(before.Rights, rights) {
		return before, tx.Commit()
	}
	if _, err = tx.ExecContext(ctx, "UPDATE access_grant SET rights="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3), string(raw), now, id); err != nil {
		return before, err
	}
	g, err := d.grant(ctx, tx, id, false)
	if err != nil {
		return g, err
	}
	changes := map[string]any{"rights": []any{before.Rights, g.Rights}}
	if dbTimestamp(before.UpdatedAt) != dbTimestamp(g.UpdatedAt) {
		changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(g.UpdatedAt)}
	}
	if err = d.entityAudit(ctx, tx, "access_grant", "updated", actor, &actor, id, ip, agent, map[string]any{"changes": changes}); err != nil {
		return g, err
	}
	return g, tx.Commit()
}
func (d *DB) DeleteGrant(ctx context.Context, actor, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	g, err := d.grant(ctx, tx, id, true)
	if err != nil {
		return err
	}
	if g.OwnerID != actor {
		return store.ErrForbidden
	}
	// Audit first; the real FK sets access_grant_id to NULL on hard delete.
	if err = d.entityAudit(ctx, tx, "access_grant", "deleted", actor, &actor, id, ip, agent, map[string]any{"snapshot": grantSnapshot(g)}); err != nil {
		return err
	}
	if _, err = tx.ExecContext(ctx, "DELETE FROM access_grant WHERE id="+d.Placeholder(1), id); err != nil {
		return err
	}
	return tx.Commit()
}
