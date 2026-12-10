package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

type codeSearchRow struct {
	ID                          int64
	Code                        string
	Owner, Item, Storage, Label sql.NullInt64
	ItemOwner                   sql.NullInt64
	LastReplenished             sql.NullString
}

func (d *DB) codeSearchResource(ctx context.Context, q rowQuerier, actor int64, row codeSearchRow) (map[string]any, error) {
	m := map[string]any{"code": row.Code, "user_id": intPtr(row.Owner)}
	var user any
	if row.Owner.Valid {
		var u store.UserBrief
		err := q.QueryRowContext(ctx, "SELECT id,name,email FROM \"user\" WHERE id="+d.Placeholder(1)+" AND deleted_at IS NULL", row.Owner.Int64).Scan(&u.ID, &u.Name, &u.Email)
		if err == nil {
			user = u
			m["user"] = u
		} else if !errors.Is(err, sql.ErrNoRows) {
			return nil, err
		}
	}
	var payload map[string]any
	if row.Storage.Valid {
		x, err := d.storage(ctx, q, actor, row.Storage.Int64, false)
		if err != nil {
			return nil, err
		}
		payload = storageSnapshot(x)
		images, err := d.imagesFor(ctx, q, "store", x.ID)
		if err != nil {
			return nil, err
		}
		payload["images"] = images
		payload["partial"] = []any{}
		m["type"] = "store"
	} else {
		x, err := d.item(ctx, q, actor, row.Item.Int64)
		if err != nil {
			return nil, err
		}
		payload = itemSnapshot(x)
		payload["deleted_at"] = nil
		images, err := d.imagesFor(ctx, q, "item", x.ID)
		if err != nil {
			return nil, err
		}
		partial, err := d.itemPartialViews(ctx, q, actor, x, true)
		if err != nil {
			return nil, err
		}
		for _, p := range partial {
			delete(p, "unit_short")
			delete(p, "unit_full")
		}
		payload["images"] = images
		payload["partial"] = partial
		m["type"] = "item"
	}
	payload["user"] = user
	m["payload"] = payload
	return m, nil
}
func (d *DB) SearchCode(ctx context.Context, actor int64, code string) (map[string]any, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	args := []any{actor}
	params := []string{}
	for _, c := range codeCandidates(code) {
		args = append(args, c)
		params = append(params, d.numbered(len(args)))
	}
	query := "SELECT c.id,c.code,c.user_id,c.item_id,c.store_id,c.label_list_id,i.user_id,CAST((SELECT max(o.created_at) FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id WHERE r.item_id=c.item_id AND o.direction='replenish' AND o.reversed_at IS NULL) AS text) FROM code c LEFT JOIN item i ON i.id=c.item_id WHERE c.code IN (" + strings.Join(params, ",") + ") AND ((c.item_id IS NULL AND c.store_id IS NULL AND c.user_id=" + d.numbered(1) + ") OR EXISTS(SELECT 1 FROM store s WHERE s.id=c.store_id AND s.deleted_at IS NULL AND " + d.visibleStore("s", 1) + ") OR EXISTS(SELECT 1 FROM item i WHERE i.id=c.item_id AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1) + ")) ORDER BY CASE WHEN c.user_id=" + d.numbered(1) + " THEN 0 ELSE 1 END,c.id DESC"
	rows, err := tx.QueryContext(ctx, query, args...)
	if err != nil {
		return nil, err
	}
	var storage, blank *codeSearchRow
	items := []codeSearchRow{}
	seen := map[int64]bool{}
	for rows.Next() {
		var x codeSearchRow
		if err = rows.Scan(&x.ID, &x.Code, &x.Owner, &x.Item, &x.Storage, &x.Label, &x.ItemOwner, &x.LastReplenished); err != nil {
			rows.Close()
			return nil, err
		}
		if x.Storage.Valid {
			if storage == nil {
				storage = &x
			}
			continue
		}
		if x.Item.Valid {
			if !seen[x.Item.Int64] {
				seen[x.Item.Int64] = true
				items = append(items, x)
			}
			continue
		}
		if blank == nil {
			blank = &x
		}
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return nil, err
	}
	var out map[string]any
	switch {
	case storage != nil:
		x, err := d.codeSearchResource(ctx, tx, actor, *storage)
		if err != nil {
			return nil, err
		}
		out = map[string]any{"data": x}
	case len(items) == 1:
		x, err := d.codeSearchResource(ctx, tx, actor, items[0])
		if err != nil {
			return nil, err
		}
		out = map[string]any{"data": x}
	case len(items) > 1:
		slices.SortStableFunc(items, func(a, b codeSearchRow) int {
			ao, bo := a.ItemOwner.Valid && a.ItemOwner.Int64 == actor, b.ItemOwner.Valid && b.ItemOwner.Int64 == actor
			if ao != bo {
				if ao {
					return -1
				}
				return 1
			}
			if a.LastReplenished.Valid != b.LastReplenished.Valid {
				if a.LastReplenished.Valid {
					return -1
				}
				return 1
			}
			if c := strings.Compare(b.LastReplenished.String, a.LastReplenished.String); c != 0 {
				return c
			}
			if a.ID > b.ID {
				return -1
			}
			if a.ID < b.ID {
				return 1
			}
			return 0
		})
		matches := []map[string]any{}
		for _, r := range items {
			x, err := d.codeSearchResource(ctx, tx, actor, r)
			if err != nil {
				return nil, err
			}
			matches = append(matches, x)
		}
		out = map[string]any{"code": code, "ambiguous": true, "matches": matches}
	case blank != nil:
		var label any
		if blank.Label.Valid {
			var id int64
			var title string
			err = tx.QueryRowContext(ctx, "SELECT id,title FROM label_list WHERE id="+d.Placeholder(1)+" AND user_id="+d.Placeholder(2)+" AND deleted_at IS NULL", blank.Label.Int64, actor).Scan(&id, &title)
			if err == nil {
				label = map[string]any{"id": id, "title": title}
			} else if !errors.Is(err, sql.ErrNoRows) {
				return nil, err
			}
		}
		out = map[string]any{"code": code, "blank": true, "label_set": label}
	default:
		return nil, store.ErrNotFound
	}
	return out, tx.Commit()
}
