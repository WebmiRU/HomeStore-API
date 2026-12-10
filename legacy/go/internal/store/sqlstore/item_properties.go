package sqlstore

import (
	"context"
	"database/sql"
	"errors"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

// Call within the item's transaction after authorization and before mutation.
// Lookups do not expose deleted/foreign property definitions or values.
func (d *DB) normalizeItemProperties(ctx context.Context, tx *sql.Tx, actor int64, input []store.ItemPropertyInput) ([]store.ItemPropertyValue, error) {
	p := d.Placeholder
	defs := map[int64]store.ItemPropertyDefinition{}
	queried := map[int64]bool{}
	owners := map[int64]int64{}
	valueQueried := map[int64]bool{}
	for _, r := range input {
		if !queried[r.PropertyID] {
			queried[r.PropertyID] = true
			var x store.ItemPropertyDefinition
			var dictionary sql.NullInt64
			err := tx.QueryRowContext(ctx, "SELECT type,dictionary_id FROM property WHERE id="+p(1)+" AND user_id="+p(2)+" AND deleted_at IS NULL", r.PropertyID, actor).Scan(&x.Type, &dictionary)
			if err != nil && !errors.Is(err, sql.ErrNoRows) {
				return nil, err
			}
			if err == nil {
				x.DictionaryID = intPtr(dictionary)
				defs[r.PropertyID] = x
			}
		}
		def, ok := defs[r.PropertyID]
		if !ok || def.Type != "dictionary" {
			continue
		}
		for _, v := range r.Values {
			if v.DictionaryValueID == nil || valueQueried[*v.DictionaryValueID] {
				continue
			}
			id := *v.DictionaryValueID
			valueQueried[id] = true
			var owner int64
			err := tx.QueryRowContext(ctx, "SELECT v.dictionary_id FROM dictionary_value v JOIN dictionary d ON d.id=v.dictionary_id WHERE v.id="+p(1)+" AND d.user_id="+p(2)+" AND v.deleted_at IS NULL AND d.deleted_at IS NULL", id, actor).Scan(&owner)
			if err != nil && !errors.Is(err, sql.ErrNoRows) {
				return nil, err
			}
			if err == nil {
				owners[id] = owner
			}
		}
	}
	return store.NormalizeItemProperties(input, defs, owners)
}

// All-or-nothing replacement. The caller must pass a normalized section
// and use the same transaction for item, stock and audit changes.
func (d *DB) replaceItemProperties(ctx context.Context, tx *sql.Tx, itemID int64, values []store.ItemPropertyValue) error {
	p := d.Placeholder
	if _, err := tx.ExecContext(ctx, "DELETE FROM item_property WHERE item_id="+p(1), itemID); err != nil {
		return err
	}
	stmt := "INSERT INTO item_property(item_id,property_id,value,dictionary_value_id,sort,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"
	for _, v := range values {
		if _, err := tx.ExecContext(ctx, stmt, itemID, v.PropertyID, v.Value, v.DictionaryValueID, v.Sort); err != nil {
			return err
		}
	}
	return nil
}
