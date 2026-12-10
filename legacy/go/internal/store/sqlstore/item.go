package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.ItemReadRepository = (*DB)(nil)

const itemSelect = "SELECT i.id,i.user_id,i.title,i.title_print,i.store_id,i.category_id,i.vendor_id,i.quantity,i.release_code_on_writeoff,i.partial_writeoff,i.created_at,i.updated_at,u.id,u.name,u.email FROM item i LEFT JOIN \"user\" u ON u.id=i.user_id AND u.deleted_at IS NULL WHERE "

func scanItem(s scanner) (store.ItemView, error) {
	var x store.ItemView
	var owner, location, category, vendor, quantity, user sql.NullInt64
	var printTitle, name, email sql.NullString
	var created, updated sql.NullTime
	err := s.Scan(&x.ID, &owner, &x.Title, &printTitle, &location, &category, &vendor, &quantity, &x.ReleaseCode, &x.PartialWriteoff, &created, &updated, &user, &name, &email)
	if errors.Is(err, sql.ErrNoRows) {
		return x, store.ErrNotFound
	}
	if err != nil {
		return x, err
	}
	x.OwnerID = intPtr(owner)
	x.StoreID = intPtr(location)
	x.CategoryID = intPtr(category)
	x.VendorID = intPtr(vendor)
	x.Quantity = intPtr(quantity)
	x.TitlePrint = stringPtr(printTitle)
	x.CreatedAt = timePtr(created)
	x.UpdatedAt = timePtr(updated)
	if user.Valid {
		x.User = &store.UserBrief{ID: user.Int64, Name: name.String, Email: email.String}
	}
	return x, nil
}
func (d *DB) item(ctx context.Context, q queryer, actor, id int64) (store.ItemView, error) {
	return scanItem(q.QueryRowContext(ctx, itemSelect+"i.deleted_at IS NULL AND "+d.visibleItem("i", 1)+" AND i.id="+d.numbered(2), actor, id))
}
func (d *DB) itemRights(ctx context.Context, q rowQuerier, actor int64, x store.ItemView) ([]string, error) {
	if x.OwnerID != nil && *x.OwnerID == actor {
		return store.FullRights(), nil
	}
	if x.StoreID == nil {
		return []string{}, nil
	}
	s, err := d.storage(ctx, q, actor, *x.StoreID, true)
	if errors.Is(err, store.ErrNotFound) {
		return []string{}, nil
	}
	if err != nil {
		return nil, err
	}
	// Ownership of a storage alone is not ownership of another user's item.
	root := s.RootID
	if root == nil {
		root = s.WarehouseID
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
func (d *DB) itemRelated(ctx context.Context, q queryer, actor int64, table string, id *int64) (map[string]any, error) {
	if id == nil {
		return nil, nil
	}
	if table != "vendor" && table != "category" {
		return nil, errors.New("invalid related table")
	}
	var title string
	var deleted sql.NullTime
	err := q.QueryRowContext(ctx, "SELECT title,deleted_at FROM "+table+" WHERE user_id="+d.Placeholder(1)+" AND id="+d.Placeholder(2), actor, *id).Scan(&title, &deleted)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	return map[string]any{"id": *id, "title": title, "deleted": deleted.Valid}, nil
}
func (d *DB) itemChain(ctx context.Context, q rowQuerier, actor int64, id *int64) ([]map[string]any, error) {
	if id == nil {
		return nil, nil
	}
	out := []map[string]any{}
	seen := map[int64]bool{}
	for id != nil && !seen[*id] {
		seen[*id] = true
		s, err := d.storage(ctx, q, actor, *id, true)
		if errors.Is(err, store.ErrNotFound) {
			break
		}
		if err != nil {
			return nil, err
		}
		m := storageSnapshot(s)
		if len(out) == 0 {
			m["deleted"] = s.DeletedAt != nil
		}
		out = append(out, m)
		id = s.ParentID
	}
	if len(out) == 0 {
		return nil, nil
	}
	return out, nil
}
func (d *DB) itemPropertyViews(ctx context.Context, q rowQuerier, actor, id int64) ([]map[string]any, error) {
	stmt := "SELECT ip.id,ip.property_id,ip.value,ip.dictionary_value_id,ip.sort,p.id,p.title,p.type,u.id,u.title_short,u.title_full,v.id,v.title FROM item_property ip LEFT JOIN property p ON p.id=ip.property_id AND p.user_id=" + d.numbered(1) + " AND p.deleted_at IS NULL LEFT JOIN unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL LEFT JOIN dictionary_value v ON v.id=ip.dictionary_value_id AND v.dictionary_id=p.dictionary_id AND v.deleted_at IS NULL WHERE ip.item_id=" + d.numbered(2) + " ORDER BY ip.property_id,ip.sort,ip.id"
	rows, err := q.QueryContext(ctx, stmt, actor, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []map[string]any{}
	for rows.Next() {
		var row, prop int64
		var raw, title, kind, short, full, valueTitle sql.NullString
		var dictionary, sort, visible, unit, valueID sql.NullInt64
		if err = rows.Scan(&row, &prop, &raw, &dictionary, &sort, &visible, &title, &kind, &unit, &short, &full, &valueID, &valueTitle); err != nil {
			return nil, err
		}
		var property, related any
		var value *string
		if visible.Valid {
			var u any
			if unit.Valid {
				u = map[string]any{"id": unit.Int64, "title_short": short.String, "title_full": full.String}
			}
			property = map[string]any{"id": visible.Int64, "title": title.String, "type": kind.String, "unit": u}
			value = store.TypedItemValue(kind.String, stringPtr(raw))
		}
		if valueID.Valid {
			related = map[string]any{"id": valueID.Int64, "title": valueTitle.String}
		}
		result = append(result, map[string]any{"id": row, "item_id": id, "property_id": prop, "property": property, "value": value, "dictionary_value_id": intPtr(dictionary), "dictionary_value": related, "sort": sort.Int64})
	}
	return result, rows.Err()
}
func (d *DB) itemPartialViews(ctx context.Context, q rowQuerier, actor int64, x store.ItemView, detail bool) ([]map[string]any, error) {
	stmt := "SELECT s.property_id,s.step,s.is_full_reason,s.sort,p.title,u.title_short,u.title_full,(SELECT ip.value FROM item_property ip WHERE ip.item_id=s.item_id AND ip.property_id=s.property_id ORDER BY ip.sort,ip.id LIMIT 1),r.remaining FROM item_partial_property s LEFT JOIN property p ON p.id=s.property_id AND p.user_id=" + d.numbered(1) + " AND p.deleted_at IS NULL LEFT JOIN unit u ON u.id=p.unit_id AND u.user_id=p.user_id AND u.deleted_at IS NULL LEFT JOIN item_partial_remaining r ON r.item_id=s.item_id AND r.property_id=s.property_id WHERE s.item_id=" + d.numbered(2) + " ORDER BY s.sort,s.property_id"
	rows, err := q.QueryContext(ctx, stmt, actor, x.ID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := []map[string]any{}
	quantity := int64(1)
	if x.Quantity != nil {
		quantity = *x.Quantity
	}
	for rows.Next() {
		var id, sort int64
		var step float64
		var fullReason bool
		var title, short, full, raw sql.NullString
		var remaining sql.NullFloat64
		if err = rows.Scan(&id, &step, &fullReason, &sort, &title, &short, &full, &raw, &remaining); err != nil {
			return nil, err
		}
		if !raw.Valid {
			continue
		}
		norm, err := stock.ParseDecimal(raw.String)
		if err != nil || norm.Cmp(stock.Int(0)) <= 0 {
			continue
		}
		rem := norm
		if remaining.Valid {
			rem, err = stock.FromFloat(remaining.Float64)
			if err != nil {
				return nil, err
			}
		}
		total := stock.Total(quantity, norm, rem)
		nf, err := norm.Float64()
		if err != nil {
			return nil, err
		}
		rf, err := rem.Float64()
		if err != nil {
			return nil, err
		}
		tf, err := total.Float64()
		if err != nil {
			return nil, err
		}
		var label any = stringPtr(title)
		if !title.Valid && !detail {
			label = stock.Int(id).String()
		}
		m := map[string]any{"property_id": id, "property_title": label, "unit_short": stringPtr(short), "unit_full": stringPtr(full), "norm": nf, "remaining": rf, "total": tf}
		if detail {
			m["step"] = step
			m["is_full_reason"] = fullReason
			m["sort"] = sort
			m["available"] = tf
		}
		result = append(result, m)
	}
	return result, rows.Err()
}
func (d *DB) hydrateItem(ctx context.Context, q rowQuerier, actor int64, x store.ItemView, detail bool) (store.ItemView, error) {
	var err error
	x.Detail = detail
	x.IsOwner = x.OwnerID != nil && *x.OwnerID == actor
	x.Rights, err = d.itemRights(ctx, q, actor, x)
	if err != nil {
		return x, err
	}
	x.Store, err = d.itemChain(ctx, q, actor, x.StoreID)
	if err != nil {
		return x, err
	}
	x.Category, err = d.itemRelated(ctx, q, actor, "category", x.CategoryID)
	if err != nil {
		return x, err
	}
	x.Vendor, err = d.itemRelated(ctx, q, actor, "vendor", x.VendorID)
	if err != nil {
		return x, err
	}
	x.Images, err = d.imagesFor(ctx, q, "item", x.ID)
	if err != nil {
		return x, err
	}
	rows, err := q.QueryContext(ctx, "SELECT code FROM code WHERE item_id="+d.Placeholder(1)+" ORDER BY sort,id", x.ID)
	if err != nil {
		return x, err
	}
	x.Codes = []string{}
	for rows.Next() {
		var code string
		if err = rows.Scan(&code); err != nil {
			rows.Close()
			return x, err
		}
		x.Codes = append(x.Codes, code)
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return x, err
	}
	if len(x.Codes) > 0 {
		x.Code = &x.Codes[0]
	}
	if detail {
		x.Properties, err = d.itemPropertyViews(ctx, q, actor, x.ID)
		if err != nil {
			return x, err
		}
	}
	x.Partial, err = d.itemPartialViews(ctx, q, actor, x, detail)
	return x, err
}
func (d *DB) Item(ctx context.Context, actor, id int64) (store.ItemView, error) {
	x, err := d.item(ctx, d.SQL, actor, id)
	if err != nil {
		return x, err
	}
	return d.hydrateItem(ctx, d.SQL, actor, x, true)
}
func (d *DB) Items(ctx context.Context, actor int64, f store.ItemFilter) ([]store.ItemView, int64, error) {
	args := []any{actor}
	conditions := []string{"i.deleted_at IS NULL", d.visibleItem("i", 1)}
	if f.CategoryID != nil {
		args = append(args, *f.CategoryID)
		p := d.numbered(len(args))
		conditions = append(conditions, "(i.category_id="+p+" OR i.category_id IN (WITH RECURSIVE tree(id) AS (SELECT id FROM category WHERE id="+p+" AND user_id="+d.numbered(1)+" AND deleted_at IS NULL UNION SELECT c.id FROM category c JOIN tree t ON c.parent_id=t.id WHERE c.user_id="+d.numbered(1)+" AND c.deleted_at IS NULL) SELECT id FROM tree))")
	}
	for _, filter := range []struct {
		column string
		id     *int64
	}{{"vendor_id", f.VendorID}, {"store_id", f.StoreID}} {
		if filter.id != nil {
			args = append(args, *filter.id)
			conditions = append(conditions, "i."+filter.column+"="+d.numbered(len(args)))
		}
	}
	condition := strings.Join(conditions, " AND ")
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM item i WHERE "+condition, args...).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := itemSelect + condition + " ORDER BY i.id DESC"
	if f.Limit > 0 {
		stmt += " LIMIT " + d.numbered(len(args)+1) + " OFFSET " + d.numbered(len(args)+2)
		args = append(args, f.Limit, f.Offset)
	}
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.ItemView{}
	for rows.Next() {
		x, err := scanItem(rows)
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
		result[i], err = d.hydrateItem(ctx, d.SQL, actor, result[i], false)
		if err != nil {
			return nil, 0, err
		}
	}
	return result, total, nil
}
