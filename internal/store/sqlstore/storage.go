package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"reflect"
	"slices"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/google/uuid"
)

var _ store.StorageRepository = (*DB)(nil)

const storageSelect = "SELECT s.id,s.user_id,s.title,s.title_print,s.parent_id,s.warehouse_id,s.warehouse_root_id,s.created_at,s.updated_at,s.deleted_at,u.id,u.name,u.email FROM store s LEFT JOIN \"user\" u ON u.id=s.user_id AND u.deleted_at IS NULL WHERE "

func scanStorage(s scanner) (store.Storage, error) {
	var x store.Storage
	var owner, parent, warehouse, root, userID sql.NullInt64
	var printTitle, name, email sql.NullString
	var created, updated, deleted sql.NullTime
	err := s.Scan(&x.ID, &owner, &x.Title, &printTitle, &parent, &warehouse, &root, &created, &updated, &deleted, &userID, &name, &email)
	if errors.Is(err, sql.ErrNoRows) {
		return x, store.ErrNotFound
	}
	if err != nil {
		return x, err
	}
	x.UserID = intPtr(owner)
	x.ParentID = intPtr(parent)
	x.WarehouseID = intPtr(warehouse)
	x.RootID = intPtr(root)
	x.TitlePrint = stringPtr(printTitle)
	x.CreatedAt = timePtr(created)
	x.UpdatedAt = timePtr(updated)
	x.DeletedAt = timePtr(deleted)
	if userID.Valid {
		x.User = &store.UserBrief{ID: userID.Int64, Name: name.String, Email: email.String}
	}
	return x, nil
}
func (d *DB) storage(ctx context.Context, q queryer, actor, id int64, includeDeleted bool) (store.Storage, error) {
	stmt := storageSelect + "s.id=" + d.numbered(2) + " AND " + d.visibleStore("s", 1)
	if !includeDeleted {
		stmt += " AND s.deleted_at IS NULL"
	}
	return scanStorage(q.QueryRowContext(ctx, stmt, actor, id))
}
func (d *DB) storageRights(ctx context.Context, q rowQuerier, actor int64, x store.Storage) ([]string, error) {
	if x.UserID != nil && *x.UserID == actor {
		return store.FullRights(), nil
	}
	root := x.RootID
	if root == nil {
		root = x.WarehouseID
	}
	if root == nil {
		return []string{}, nil
	}
	w, err := d.warehouse(ctx, q, actor, *root, false, false)
	if errors.Is(err, store.ErrNotFound) {
		return []string{}, nil
	}
	if err != nil {
		return nil, err
	}
	return d.rightsForWarehouse(ctx, q, actor, w.ID, w.UserID)
}
func storageSnapshot(x store.Storage) map[string]any {
	return map[string]any{"id": x.ID, "user_id": x.UserID, "title": x.Title, "title_print": x.TitlePrint, "parent_id": x.ParentID, "warehouse_id": x.WarehouseID, "warehouse_root_id": x.RootID, "created_at": dbTimestamp(x.CreatedAt), "updated_at": dbTimestamp(x.UpdatedAt), "deleted_at": dbTimestamp(x.DeletedAt)}
}
func (d *DB) hydrateStorage(ctx context.Context, q rowQuerier, actor int64, x store.Storage) (store.Storage, error) {
	var err error
	x.Rights, err = d.storageRights(ctx, q, actor, x)
	if err != nil {
		return x, err
	}
	x.IsOwner = x.UserID != nil && *x.UserID == actor
	x.CanCreate = slices.Contains(x.Rights, "create")
	x.CanEdit = slices.Contains(x.Rights, "edit")
	x.CanDelete = slices.Contains(x.Rights, "delete")
	x.Images, err = d.imagesFor(ctx, q, "store", x.ID)
	if err != nil {
		return x, err
	}
	var code sql.NullString
	err = q.QueryRowContext(ctx, "SELECT code FROM code WHERE store_id="+d.Placeholder(1)+" ORDER BY sort,id LIMIT 1", x.ID).Scan(&code)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return x, err
	}
	x.Code = stringPtr(code)
	if x.WarehouseID != nil {
		var id int64
		var title string
		var deleted sql.NullTime
		stmt := "SELECT w.id,w.title,w.deleted_at FROM warehouse w WHERE w.id=" + d.numbered(2) + " AND " + d.visibleWarehouse("w", 1)
		err = q.QueryRowContext(ctx, stmt, actor, *x.WarehouseID).Scan(&id, &title, &deleted)
		if err == nil {
			x.Warehouse = map[string]any{"id": id, "title": title, "deleted": deleted.Valid}
		} else if !errors.Is(err, sql.ErrNoRows) {
			return x, err
		}
	}
	x.Parents = []map[string]any{}
	seen := map[int64]bool{x.ID: true}
	for id := x.ParentID; id != nil && !seen[*id]; {
		seen[*id] = true
		parent, err := d.storage(ctx, q, actor, *id, true)
		if errors.Is(err, store.ErrNotFound) {
			break
		}
		if err != nil {
			return x, err
		}
		x.Parents = append(x.Parents, storageSnapshot(parent))
		id = parent.ParentID
	}
	return x, nil
}
func (d *DB) Storage(ctx context.Context, actor, id int64) (store.Storage, error) {
	x, err := d.storage(ctx, d.SQL, actor, id, false)
	if err != nil {
		return x, err
	}
	return d.hydrateStorage(ctx, d.SQL, actor, x)
}
func (d *DB) Storages(ctx context.Context, actor, limit, offset int64) ([]store.Storage, int64, error) {
	condition := d.visibleStore("s", 1) + " AND s.deleted_at IS NULL"
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM store s WHERE "+condition, actor).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := storageSelect + condition + " ORDER BY s.id DESC"
	args := []any{actor}
	if limit > 0 {
		stmt += " LIMIT " + d.numbered(2) + " OFFSET " + d.numbered(3)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.Storage{}
	for rows.Next() {
		x, err := scanStorage(rows)
		if err != nil {
			return nil, 0, err
		}
		result = append(result, x)
	}
	if err = rows.Err(); err != nil {
		return nil, 0, err
	}
	rows.Close()
	for i := range result {
		result[i], err = d.hydrateStorage(ctx, d.SQL, actor, result[i])
		if err != nil {
			return nil, 0, err
		}
	}
	return result, total, nil
}

// Serialize hierarchy mutations across Go connections so competing moves
// cannot create a cycle or leave a stale root. SQLite uses one writer.
func (d *DB) lockStoreTree(ctx context.Context, tx *sql.Tx) error {
	if d.dialect != store.Postgres {
		return nil
	}
	_, err := tx.ExecContext(ctx, "SELECT pg_advisory_xact_lock(486731029)")
	return err
}
func (d *DB) storageDescendants(ctx context.Context, q rowQuerier, id int64) ([]int64, error) {
	stmt := "WITH RECURSIVE tree(id) AS (SELECT id FROM store WHERE id=" + d.Placeholder(1) + " UNION SELECT s.id FROM store s JOIN tree t ON s.parent_id=t.id) SELECT id FROM tree ORDER BY id"
	rows, err := q.QueryContext(ctx, stmt, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []int64{}
	for rows.Next() {
		var n int64
		if err = rows.Scan(&n); err != nil {
			return nil, err
		}
		if n != id {
			out = append(out, n)
		}
	}
	return out, rows.Err()
}
func (d *DB) resolveStorageRoot(ctx context.Context, tx *sql.Tx, actor, id int64, x store.Storage) (*int64, error) {
	if x.ParentID != nil && x.WarehouseID != nil {
		return nil, store.ErrStoreLocation
	}
	if x.ParentID != nil {
		if *x.ParentID == id {
			return nil, store.ErrStoreCycle
		}
		parent, err := d.storage(ctx, tx, actor, *x.ParentID, false)
		if errors.Is(err, store.ErrNotFound) {
			return nil, &store.ReferenceError{Field: "parent_id", ID: *x.ParentID}
		}
		if err != nil {
			return nil, err
		}
		if id != 0 {
			desc, err := d.storageDescendants(ctx, tx, id)
			if err != nil {
				return nil, err
			}
			if slices.Contains(desc, *x.ParentID) {
				return nil, store.ErrStoreCycle
			}
		}
		rights, err := d.storageRights(ctx, tx, actor, parent)
		if err != nil {
			return nil, err
		}
		if !slices.Contains(rights, "create") {
			return nil, store.ErrForbidden
		}
		root := parent.RootID
		if root == nil {
			root = parent.WarehouseID
		}
		return root, nil
	}
	if x.WarehouseID != nil {
		w, err := d.warehouse(ctx, tx, actor, *x.WarehouseID, true, true)
		if errors.Is(err, store.ErrNotFound) {
			return nil, &store.ReferenceError{Field: "warehouse_id", ID: *x.WarehouseID}
		}
		if err != nil {
			return nil, err
		}
		rights, err := d.rightsForWarehouse(ctx, tx, actor, w.ID, w.UserID)
		if err != nil {
			return nil, err
		}
		if !slices.Contains(rights, "create") {
			return nil, store.ErrForbidden
		}
		return x.WarehouseID, nil
	}
	return nil, nil
}
func (d *DB) visibleCode(alias string, n int) string {
	p := d.numbered(n)
	return "(" + alias + ".user_id=" + p + " OR EXISTS(SELECT 1 FROM store s WHERE s.id=" + alias + ".store_id AND " + d.visibleStore("s", n) + ") OR EXISTS(SELECT 1 FROM item i WHERE i.id=" + alias + ".item_id AND " + d.visibleItem("i", n) + "))"
}
func (d *DB) bindStoreCode(ctx context.Context, tx *sql.Tx, actor, id int64, value string) error {
	p := d.Placeholder
	remove := func() error { _, err := tx.ExecContext(ctx, "DELETE FROM code WHERE store_id="+p(1), id); return err }
	if value == "" {
		return remove()
	}
	// Inspect all visible collisions, not an arbitrary first matching row.
	// Unrelated users' private codes do not leak through a conflict response.
	stmt := "SELECT c.id,c.store_id,c.item_id,c.user_id FROM code c WHERE c.code=" + d.numbered(2) + " AND " + d.visibleCode("c", 1) + " ORDER BY CASE WHEN c.user_id=" + d.numbered(1) + " THEN 0 ELSE 1 END,c.id DESC"
	rows, err := tx.QueryContext(ctx, stmt, actor, value)
	if err != nil {
		return err
	}
	var own bool
	var orphan int64
	for rows.Next() {
		var codeID int64
		var storage, item, user sql.NullInt64
		if err = rows.Scan(&codeID, &storage, &item, &user); err != nil {
			rows.Close()
			return err
		}
		if item.Valid {
			rows.Close()
			return store.ErrCodeItemConflict
		}
		if storage.Valid && storage.Int64 != id {
			rows.Close()
			return store.ErrCodeStoreConflict
		}
		if storage.Valid {
			own = true
		}
		if !storage.Valid && !item.Valid && user.Valid && user.Int64 == actor && orphan == 0 {
			orphan = codeID
		}
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return err
	}
	if own {
		return nil
	}
	if err = remove(); err != nil {
		return err
	}
	if orphan != 0 {
		res, err := tx.ExecContext(ctx, "UPDATE code SET store_id="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2)+" AND user_id="+p(3)+" AND store_id IS NULL AND item_id IS NULL", id, orphan, actor)
		if err != nil {
			return err
		}
		n, err := res.RowsAffected()
		if err != nil {
			return err
		}
		if n != 1 {
			return store.ErrCodeStoreConflict
		}
		return nil
	}
	_, err = tx.ExecContext(ctx, "INSERT INTO code(code,store_id,user_id,sort,created_at,updated_at) VALUES ("+p(1)+","+p(2)+","+p(3)+",0,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)", value, id, actor)
	return err
}
func (d *DB) SaveStorage(ctx context.Context, actor, id int64, patch store.StoragePatch, ip, agent string) (store.Storage, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.Storage{}, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return store.Storage{}, err
	}
	p := d.Placeholder
	now := nowSQL()
	var before store.Storage
	if id != 0 {
		before, err = d.storage(ctx, tx, actor, id, false)
		if err != nil {
			return before, err
		}
		rights, err := d.storageRights(ctx, tx, actor, before)
		if err != nil {
			return before, err
		}
		if !slices.Contains(rights, "edit") {
			return before, store.ErrForbidden
		}
	}
	x := before
	if patch.Title != nil {
		x.Title = *patch.Title
	}
	if patch.TitlePrint.Present {
		x.TitlePrint = patch.TitlePrint.Value
	}
	if patch.Parent.Present {
		x.ParentID = patch.Parent.Value
	}
	if patch.Warehouse.Present {
		x.WarehouseID = patch.Warehouse.Value
	}
	moved := !reflect.DeepEqual(before.ParentID, x.ParentID) || !reflect.DeepEqual(before.WarehouseID, x.WarehouseID)
	var descendants []int64
	if id == 0 || moved {
		x.RootID, err = d.resolveStorageRoot(ctx, tx, actor, id, x)
		if err != nil {
			return x, err
		}
		if id != 0 && moved {
			descendants, err = d.storageDescendants(ctx, tx, id)
			if err != nil {
				return x, err
			}
			for _, child := range descendants {
				sub, err := d.storage(ctx, tx, actor, child, true)
				if errors.Is(err, store.ErrNotFound) {
					return x, store.ErrForbidden
				}
				if err != nil {
					return x, err
				}
				rights, err := d.storageRights(ctx, tx, actor, sub)
				if err != nil {
					return x, err
				}
				if !slices.Contains(rights, "edit") {
					return x, store.ErrForbidden
				}
			}
		}
	}
	if id == 0 {
		if patch.Title == nil {
			return x, errors.New("missing title")
		}
		stmt := "INSERT INTO store(user_id,title,title_print,parent_id,warehouse_id,warehouse_root_id,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + p(6) + "," + p(7) + "," + p(8) + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, stmt, actor, x.Title, x.TitlePrint, x.ParentID, x.WarehouseID, x.RootID, now, now).Scan(&id); err != nil {
			return x, err
		}
		x, err = d.storage(ctx, tx, actor, id, false)
		if err != nil {
			return x, err
		}
		if err = d.entityAudit(ctx, tx, "store", "created", actor, x.UserID, id, ip, agent, map[string]any{"snapshot": storageSnapshot(x)}); err != nil {
			return x, err
		}
		code := ""
		if patch.Code.Value != nil {
			code = *patch.Code.Value
		}
		if code == "" {
			u, err := uuid.NewV7()
			if err != nil {
				return x, err
			}
			code = u.String()
		}
		if err = d.bindStoreCode(ctx, tx, actor, id, code); err != nil {
			return x, err
		}
		if err = d.attachImages(ctx, tx, "store", id, patch.Images); err != nil {
			return x, err
		}
	} else {
		changes := map[string]any{}
		a, b := storageSnapshot(before), storageSnapshot(x)
		for _, k := range []string{"title", "title_print", "parent_id", "warehouse_id", "warehouse_root_id"} {
			if !reflect.DeepEqual(a[k], b[k]) {
				changes[k] = []any{a[k], b[k]}
			}
		}
		if len(changes) > 0 {
			stmt := "UPDATE store SET title=" + p(1) + ",title_print=" + p(2) + ",parent_id=" + p(3) + ",warehouse_id=" + p(4) + ",warehouse_root_id=" + p(5) + ",updated_at=" + p(6) + " WHERE id=" + p(7)
			if _, err = tx.ExecContext(ctx, stmt, x.Title, x.TitlePrint, x.ParentID, x.WarehouseID, x.RootID, now, id); err != nil {
				return x, err
			}
			x, err = d.storage(ctx, tx, actor, id, false)
			if err != nil {
				return x, err
			}
			if dbTimestamp(before.UpdatedAt) != dbTimestamp(x.UpdatedAt) {
				changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(x.UpdatedAt)}
			}
			if err = d.entityAudit(ctx, tx, "store", "updated", actor, x.UserID, id, ip, agent, map[string]any{"changes": changes}); err != nil {
				return x, err
			}
			for _, child := range descendants {
				var oldRoot, owner sql.NullInt64
				if err = tx.QueryRowContext(ctx, "SELECT warehouse_root_id,user_id FROM store WHERE id="+p(1), child).Scan(&oldRoot, &owner); err != nil {
					return x, err
				}
				if reflect.DeepEqual(intPtr(oldRoot), x.RootID) {
					continue
				}
				if _, err = tx.ExecContext(ctx, "UPDATE store SET warehouse_root_id="+p(1)+" WHERE id="+p(2), x.RootID, child); err != nil {
					return x, err
				}
				if err = d.entityAudit(ctx, tx, "store", "updated", actor, intPtr(owner), child, ip, agent, map[string]any{"changes": map[string]any{"warehouse_root_id": []any{intPtr(oldRoot), x.RootID}}}); err != nil {
					return x, err
				}
			}
		}
		if patch.Code.Present {
			code := ""
			if patch.Code.Value != nil {
				code = *patch.Code.Value
			}
			if err = d.bindStoreCode(ctx, tx, actor, id, code); err != nil {
				return x, err
			}
		}
	}
	x, err = d.hydrateStorage(ctx, tx, actor, x)
	if err != nil {
		return x, err
	}
	return x, tx.Commit()
}
func (d *DB) DeleteStorage(ctx context.Context, actor, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	x, err := d.storage(ctx, tx, actor, id, false)
	if err != nil {
		return err
	}
	rights, err := d.storageRights(ctx, tx, actor, x)
	if err != nil {
		return err
	}
	if !slices.Contains(rights, "delete") {
		return store.ErrForbidden
	}
	p := d.Placeholder
	now := nowSQL()
	if _, err = tx.ExecContext(ctx, "UPDATE store SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3), now, now, id); err != nil {
		return err
	}
	if err = d.entityAudit(ctx, tx, "store", "deleted", actor, x.UserID, id, ip, agent, map[string]any{"snapshot": storageSnapshot(x)}); err != nil {
		return err
	}
	return tx.Commit()
}
