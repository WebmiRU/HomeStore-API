package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"math"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/google/uuid"
)

var _ store.ItemWriteRepository = (*DB)(nil)

func itemSnapshot(x store.ItemView) map[string]any {
	return map[string]any{"id": x.ID, "user_id": x.OwnerID, "title": x.Title, "title_print": x.TitlePrint, "store_id": x.StoreID, "category_id": x.CategoryID, "vendor_id": x.VendorID, "quantity": x.Quantity, "release_code_on_writeoff": x.ReleaseCode, "partial_writeoff": x.PartialWriteoff, "created_at": dbTimestamp(x.CreatedAt), "updated_at": dbTimestamp(x.UpdatedAt)}
}
func (d *DB) itemDestination(ctx context.Context, tx *sql.Tx, actor int64, id *int64) error {
	if id == nil {
		return nil
	}
	x, err := d.storage(ctx, tx, actor, *id, false)
	if errors.Is(err, store.ErrNotFound) {
		return store.ErrForbidden
	}
	if err != nil {
		return err
	}
	rights, err := d.storageRights(ctx, tx, actor, x)
	if err != nil {
		return err
	}
	if !slices.Contains(rights, "create") {
		return store.ErrForbidden
	}
	return nil
}
func (d *DB) checkItemCatalog(ctx context.Context, tx *sql.Tx, actor int64, table string, id *int64) error {
	if id == nil {
		return nil
	}
	if table != "category" && table != "vendor" {
		return errors.New("invalid catalog")
	}
	var found int64
	err := tx.QueryRowContext(ctx, "SELECT id FROM "+table+" WHERE user_id="+d.Placeholder(1)+" AND id="+d.Placeholder(2), actor, *id).Scan(&found)
	if errors.Is(err, sql.ErrNoRows) {
		return &store.ReferenceError{Field: table + "_id", ID: *id}
	}
	return err
}
func (d *DB) syncItemCodes(ctx context.Context, tx *sql.Tx, actor, id int64, release bool, codes []string) error {
	normalized := []string{}
	seen := map[string]bool{}
	for _, code := range codes {
		code = strings.TrimSpace(code)
		if code != "" && !seen[code] {
			seen[code] = true
			normalized = append(normalized, code)
		}
	}
	if len(normalized) == 0 && !release {
		u, err := uuid.NewV7()
		if err != nil {
			return err
		}
		normalized = append(normalized, u.String())
	}
	p := d.numbered
	for _, code := range normalized {
		var count int64
		if err := tx.QueryRowContext(ctx, "SELECT count(*) FROM code c WHERE c.store_id IS NOT NULL AND c.code="+p(2)+" AND "+d.visibleCode("c", 1), actor, code).Scan(&count); err != nil {
			return err
		}
		if count > 0 {
			return store.ErrCodeStoreConflict
		}
	}
	rows, err := tx.QueryContext(ctx, "SELECT id,code FROM code WHERE item_id="+p(1)+" ORDER BY sort,id", id)
	if err != nil {
		return err
	}
	existing := map[string][]int64{}
	oldIDs := []int64{}
	for rows.Next() {
		var n int64
		var c string
		if err = rows.Scan(&n, &c); err != nil {
			rows.Close()
			return err
		}
		existing[c] = append(existing[c], n)
		oldIDs = append(oldIDs, n)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return err
	}
	used := map[int64]bool{}
	for sort, code := range normalized {
		if list := existing[code]; len(list) > 0 {
			n := list[0]
			used[n] = true
			existing[code] = list[1:]
			if _, err = tx.ExecContext(ctx, "UPDATE code SET sort="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2)+" AND sort<>"+p(1), sort, n); err != nil {
				return err
			}
			continue
		}
		var n int64
		stmt := "SELECT id FROM code WHERE user_id=" + p(1) + " AND code=" + p(2) + " AND item_id IS NULL AND store_id IS NULL ORDER BY id DESC LIMIT 1"
		if d.dialect == store.Postgres {
			stmt += " FOR UPDATE"
		}
		err = tx.QueryRowContext(ctx, stmt, actor, code).Scan(&n)
		if errors.Is(err, sql.ErrNoRows) {
			if _, err = tx.ExecContext(ctx, "INSERT INTO code(code,item_id,user_id,sort,created_at,updated_at) VALUES ("+p(1)+","+p(2)+","+p(3)+","+p(4)+",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)", code, id, actor, sort); err != nil {
				return err
			}
		} else if err != nil {
			return err
		} else {
			res, err := tx.ExecContext(ctx, "UPDATE code SET item_id="+p(1)+",sort="+p(2)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(3)+" AND user_id="+p(4)+" AND item_id IS NULL AND store_id IS NULL", id, sort, n, actor)
			if err != nil {
				return err
			}
			count, err := res.RowsAffected()
			if err != nil {
				return err
			}
			if count != 1 {
				return errors.New("code attachment changed concurrently")
			}
		}
	}
	for _, n := range oldIDs {
		if !used[n] {
			if _, err = tx.ExecContext(ctx, "DELETE FROM code WHERE id="+p(1)+" AND item_id="+p(2), n, id); err != nil {
				return err
			}
		}
	}
	return nil
}
func (d *DB) createPartialSettings(ctx context.Context, tx *sql.Tx, actor, id int64, settings []store.ItemPartialInput) error {
	p := d.Placeholder
	seen := map[int64]bool{}
	for _, s := range settings {
		if s.Step <= 0 || math.IsNaN(s.Step) || math.IsInf(s.Step, 0) || seen[s.PropertyID] {
			return store.ErrPartialSettings
		}
		seen[s.PropertyID] = true
		var kind string
		var raw sql.NullString
		var count int64
		q := "SELECT p.type,(SELECT ip.value FROM item_property ip WHERE ip.item_id=" + d.numbered(3) + " AND ip.property_id=p.id ORDER BY ip.sort,ip.id LIMIT 1),(SELECT count(*) FROM item_property ip WHERE ip.item_id=" + d.numbered(3) + " AND ip.property_id=p.id) FROM property p WHERE p.user_id=" + d.numbered(1) + " AND p.id=" + d.numbered(2) + " AND p.deleted_at IS NULL"
		err := tx.QueryRowContext(ctx, q, actor, s.PropertyID, id).Scan(&kind, &raw, &count)
		if errors.Is(err, sql.ErrNoRows) {
			return store.ErrPartialSettings
		}
		if err != nil {
			return err
		}
		if kind != "int" && kind != "float" || !raw.Valid || count != 1 {
			return store.ErrPartialSettings
		}
		norm, err := stock.ParseDecimal(raw.String)
		if err != nil || norm.Cmp(stock.Int(0)) <= 0 {
			return store.ErrPartialSettings
		}
		q = "INSERT INTO item_partial_property(item_id,property_id,step,is_full_reason,sort,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"
		if _, err = tx.ExecContext(ctx, q, id, s.PropertyID, s.Step, s.FullReason, s.Sort); err != nil {
			return err
		}
	}
	return nil
}
func (d *DB) initialItemMovement(ctx context.Context, tx *sql.Tx, actor int64, x store.ItemView) error {
	if x.Quantity == nil || *x.Quantity <= 0 {
		return nil
	}
	zero := int64(0)
	rows := []store.MovementRow{}
	for _, v := range x.Partial {
		property := v["property_id"].(int64)
		amount := v["total"].(float64)
		if amount <= 0 {
			continue
		}
		title, _ := v["property_title"].(*string)
		if title == nil {
			s := stock.Int(property).String()
			title = &s
		}
		before := float64(0)
		rows = append(rows, store.MovementRow{ItemID: &x.ID, OwnerID: x.OwnerID, ItemTitle: x.Title, Before: &zero, After: x.Quantity, PropertyID: &property, PropertyTitle: title, Amount: &amount, PropertyBefore: &before, PropertyAfter: &amount})
	}
	if len(rows) == 0 {
		rows = append(rows, store.MovementRow{ItemID: &x.ID, OwnerID: x.OwnerID, ItemTitle: x.Title, Quantity: *x.Quantity, Before: &zero, After: x.Quantity})
	}
	comment := "Заведение карточки"
	_, err := d.recordMovement(ctx, tx, actor, "replenish", &comment, nil, rows)
	return err
}
func (d *DB) CreateItem(ctx context.Context, actor int64, input store.ItemCreate, ip, agent string) (store.ItemView, error) {
	var out store.ItemView
	if input.Quantity != nil && *input.Quantity < 0 {
		return out, store.ErrInvalidQuantity
	}
	if input.ReleaseCode && len(input.Partial) > 0 {
		return out, store.ErrPartialSettings
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return out, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return out, err
	}
	if err = d.itemDestination(ctx, tx, actor, input.StoreID); err != nil {
		return out, err
	}
	if err = d.checkItemCatalog(ctx, tx, actor, "category", input.CategoryID); err != nil {
		return out, err
	}
	if err = d.checkItemCatalog(ctx, tx, actor, "vendor", input.VendorID); err != nil {
		return out, err
	}
	properties, err := d.normalizeItemProperties(ctx, tx, actor, input.Properties)
	if err != nil {
		return out, err
	}
	p := d.Placeholder
	now := nowSQL()
	var id int64
	quantity := input.Quantity
	if input.ReleaseCode {
		n := int64(0)
		quantity = &n
	}
	stmt := "INSERT INTO item(user_id,title,title_print,store_id,category_id,vendor_id,quantity,release_code_on_writeoff,partial_writeoff,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + p(6) + "," + p(7) + "," + p(8) + "," + p(9) + "," + p(10) + "," + p(11) + ") RETURNING id"
	if err = tx.QueryRowContext(ctx, stmt, actor, input.Title, input.TitlePrint, input.StoreID, input.CategoryID, input.VendorID, quantity, input.ReleaseCode, len(input.Partial) > 0, now, now).Scan(&id); err != nil {
		return out, err
	}
	if err = d.syncItemCodes(ctx, tx, actor, id, input.ReleaseCode, input.Codes); err != nil {
		return out, err
	}
	if input.ReleaseCode {
		if _, err = tx.ExecContext(ctx, "UPDATE item SET quantity=(SELECT count(*) FROM code WHERE item_id="+d.numbered(1)+") WHERE id="+d.numbered(1), id); err != nil {
			return out, err
		}
	}
	if err = d.replaceItemProperties(ctx, tx, id, properties); err != nil {
		return out, err
	}
	if err = d.createPartialSettings(ctx, tx, actor, id, input.Partial); err != nil {
		return out, err
	}
	if err = d.attachImages(ctx, tx, "item", id, input.Images); err != nil {
		return out, err
	}
	out, err = d.item(ctx, tx, actor, id)
	if err != nil {
		return out, err
	}
	out, err = d.hydrateItem(ctx, tx, actor, out, true)
	if err != nil {
		return out, err
	}
	if err = d.entityAudit(ctx, tx, "item", "created", actor, out.OwnerID, id, ip, agent, map[string]any{"snapshot": itemSnapshot(out)}); err != nil {
		return out, err
	}
	if err = d.initialItemMovement(ctx, tx, actor, out); err != nil {
		return out, err
	}
	out.Conflicts, err = d.itemConflicts(ctx, tx, actor, id)
	if err != nil {
		return out, err
	}
	return out, tx.Commit()
}
func (d *DB) itemConflicts(ctx context.Context, q rowQuerier, actor, id int64) (any, error) {
	stmt := "SELECT c.code,i.id,i.title FROM code c JOIN item i ON i.id=c.item_id WHERE c.item_id<>" + d.numbered(2) + " AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1) + " AND c.code IN (SELECT code FROM code WHERE item_id=" + d.numbered(2) + ") ORDER BY c.code,c.id"
	rows, err := q.QueryContext(ctx, stmt, actor, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := map[string][]map[string]any{}
	for rows.Next() {
		var code, title string
		var item int64
		if err = rows.Scan(&code, &item, &title); err != nil {
			return nil, err
		}
		result[code] = append(result[code], map[string]any{"id": item, "title": title})
	}
	if err = rows.Err(); err != nil {
		return nil, err
	}
	if len(result) == 0 {
		return []any{}, nil
	}
	return result, nil
}
func (d *DB) DeleteItem(ctx context.Context, actor, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	x, err := d.item(ctx, tx, actor, id)
	if err != nil {
		return err
	}
	rights, err := d.itemRights(ctx, tx, actor, x)
	if err != nil {
		return err
	}
	if !slices.Contains(rights, "delete") {
		return store.ErrForbidden
	}
	p := d.Placeholder
	now := nowSQL()
	if _, err = tx.ExecContext(ctx, "UPDATE item SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3)+" AND deleted_at IS NULL", now, now, id); err != nil {
		return err
	}
	snapshot := itemSnapshot(x)
	snapshot["deleted_at"] = nil
	if err = d.entityAudit(ctx, tx, "item", "deleted", actor, x.OwnerID, id, ip, agent, map[string]any{"snapshot": snapshot}); err != nil {
		return err
	}
	return tx.Commit()
}
