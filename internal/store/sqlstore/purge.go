package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

// All requested purges are atomic. Cascades may remove descendants belonging
// to the same owner but must not delete another owner's rows.
func (d *DB) TrashPurge(ctx context.Context, actor int64, section string, ids []int64) ([]string, error) {
	table, ok := trashTables[section]
	if !ok {
		return nil, store.ErrNotFound
	}
	if section == "user" {
		return nil, store.ErrForbidden
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return nil, err
	}
	p := d.numbered
	titles := []string{}
	for _, id := range ids {
		where := "x.deleted_at IS NOT NULL AND " + d.trashOwner(section, 1) + " AND x.id=" + p(2)
		var title string
		err = tx.QueryRowContext(ctx, "SELECT "+trashTitle(section)+" FROM "+table+" x WHERE "+where, actor, id).Scan(&title)
		if errors.Is(err, sql.ErrNoRows) {
			continue
		}
		if err != nil {
			return nil, err
		}
		if section == "store" || section == "category" {
			// A parent reference is a destructive FK. Check the entire subtree,
			// including live records and cycles in imported data.
			q := "WITH RECURSIVE tree(id) AS (SELECT id FROM " + table + " WHERE id=" + p(2) + " UNION SELECT s.id FROM " + table + " s JOIN tree t ON s.parent_id=t.id) SELECT count(*) FROM " + table + " s JOIN tree t ON t.id=s.id WHERE s.user_id IS NULL OR s.user_id<>" + p(1)
			var n int64
			if err = tx.QueryRowContext(ctx, q, actor, id).Scan(&n); err != nil {
				return nil, err
			}
			if n > 0 {
				return nil, store.ErrForbidden
			}
		}
		switch section {
		case "warehouse":
			// The actual Laravel FK uses SET NULL. Preserve stores and their items;
			// also remove stale denormalized warehouse roots and specific grants.
			for _, q := range []string{"UPDATE store SET warehouse_root_id=NULL WHERE warehouse_root_id=" + p(1), "UPDATE store SET warehouse_id=NULL WHERE warehouse_id=" + p(1), "DELETE FROM access_grant WHERE entity_type='warehouse' AND entity_id=" + p(1)} {
				if _, err = tx.ExecContext(ctx, q, id); err != nil {
					return nil, err
				}
			}
		case "label-list":
			// SQLite's legacy-compatible schema has no code→label_list FK yet.
			// Preserve physical labels in both DBs.
			if _, err = tx.ExecContext(ctx, "UPDATE code SET label_list_id=NULL WHERE label_list_id="+p(1), id); err != nil {
				return nil, err
			}
		case "property", "dictionary", "dictionary-value":
			// Shared item editors may have attached their own properties to another
			// owner's item. Do not cascade-delete such values without that owner.
			filter := "ip.property_id=" + p(2)
			if section == "dictionary" {
				filter = "ip.dictionary_value_id IN (SELECT id FROM dictionary_value WHERE dictionary_id=" + p(2) + ")"
			}
			if section == "dictionary-value" {
				filter = "ip.dictionary_value_id=" + p(2)
			}
			var n int64
			q := "SELECT count(*) FROM item_property ip JOIN item i ON i.id=ip.item_id WHERE (" + filter + ") AND (i.user_id IS NULL OR i.user_id<>" + p(1) + ")"
			if err = tx.QueryRowContext(ctx, q, actor, id).Scan(&n); err != nil {
				return nil, err
			}
			if n > 0 {
				return nil, store.ErrForbidden
			}
			if section == "property" {
				for _, t := range []string{"item_partial_property", "item_partial_remaining"} {
					q = "SELECT count(*) FROM " + t + " s JOIN item i ON i.id=s.item_id WHERE s.property_id=" + p(2) + " AND (i.user_id IS NULL OR i.user_id<>" + p(1) + ")"
					if err = tx.QueryRowContext(ctx, q, actor, id).Scan(&n); err != nil {
						return nil, err
					}
					if n > 0 {
						return nil, store.ErrForbidden
					}
				}
				// A configured consumable property carries stock. Refuse its physical
				// deletion until the owner removes the partial configuration explicitly.
				if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM item_partial_property WHERE property_id="+p(1), id).Scan(&n); err != nil {
					return nil, err
				}
				if n > 0 {
					return nil, store.ErrForbidden
				}
			}
		}
		res, err := tx.ExecContext(ctx, "DELETE FROM "+table+" AS x WHERE "+where, actor, id)
		if err != nil {
			return nil, err
		}
		n, err := res.RowsAffected()
		if err != nil {
			return nil, err
		}
		if n > 0 {
			titles = append(titles, title)
		}
	}
	return titles, tx.Commit()
}
