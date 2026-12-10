package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"reflect"
	"slices"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func effectiveQuantity(q *int64) int64 {
	if q == nil {
		return 1
	}
	return *q
}

type partialConfig struct {
	Settings []stock.PartialSetting
	Titles   map[int64]string
}

func (d *DB) loadPartialConfig(ctx context.Context, tx *sql.Tx, id int64) (partialConfig, error) {
	out := partialConfig{Titles: map[int64]string{}}
	q := "SELECT s.property_id,s.is_full_reason,p.title,p.type,(SELECT ip.value FROM item_property ip WHERE ip.item_id=s.item_id AND ip.property_id=s.property_id ORDER BY ip.sort,ip.id LIMIT 1),(SELECT count(*) FROM item_property ip WHERE ip.item_id=s.item_id AND ip.property_id=s.property_id),r.remaining FROM item_partial_property s JOIN property p ON p.id=s.property_id LEFT JOIN item_partial_remaining r ON r.item_id=s.item_id AND r.property_id=s.property_id WHERE s.item_id=" + d.Placeholder(1) + " ORDER BY s.sort,s.property_id"
	rows, err := tx.QueryContext(ctx, q, id)
	if err != nil {
		return out, err
	}
	defer rows.Close()
	for rows.Next() {
		var x stock.PartialSetting
		var title, kind string
		var raw sql.NullString
		var count int64
		var rem sql.NullFloat64
		if err = rows.Scan(&x.PropertyID, &x.FullReason, &title, &kind, &raw, &count, &rem); err != nil {
			return out, err
		}
		if (kind != "int" && kind != "float") || !raw.Valid || count != 1 {
			return out, store.ErrPartialSettings
		}
		x.Norm, err = stock.ParseDecimal(raw.String)
		if err != nil || x.Norm.Cmp(stock.Int(0)) <= 0 {
			return out, store.ErrPartialSettings
		}
		if rem.Valid {
			n, err := stock.FromFloat(rem.Float64)
			if err != nil {
				return out, err
			}
			x.Remaining = &n
		}
		out.Settings = append(out.Settings, x)
		out.Titles[x.PropertyID] = title
	}
	return out, rows.Err()
}
func (d *DB) writeRemainders(ctx context.Context, tx *sql.Tx, id int64, result stock.NormResult) error {
	p := d.Placeholder
	q := "INSERT INTO item_partial_remaining(item_id,property_id,remaining,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) ON CONFLICT(item_id,property_id) DO UPDATE SET remaining=excluded.remaining,updated_at=CURRENT_TIMESTAMP"
	for property, rem := range result.Remaining {
		n, err := rem.Float64()
		if err != nil {
			return err
		}
		if _, err = tx.ExecContext(ctx, q, id, property, n); err != nil {
			return err
		}
	}
	return nil
}
func decimalFloat(d stock.Decimal) float64 { v, _ := d.Float64(); return v }
func normPrompt(c stock.NormChange, required *stock.NormDecisionRequired) error {
	old := map[int64]stock.PartialSetting{}
	for _, p := range c.Old {
		old[p.PropertyID] = p
	}
	newNorm := map[int64]stock.Decimal{}
	for _, p := range c.New {
		newNorm[p.PropertyID] = p.Norm
	}
	rows := []map[string]any{}
	previews := map[string]stock.NormResult{}
	fits := map[string]bool{}
	for _, mode := range []string{"keep", "recalculate"} {
		preview := c
		preview.Decisions = map[int64]string{}
		for id, v := range c.Decisions {
			preview.Decisions[id] = v
		}
		for _, id := range required.IDs {
			preview.Decisions[id] = mode
		}
		r, err := stock.PlanNormChange(preview)
		previews[mode] = r
		fits[mode] = err == nil
	}
	for _, id := range required.IDs {
		prev := old[id]
		rem := prev.Norm
		if prev.Remaining != nil {
			rem = *prev.Remaining
		}
		outcomes := map[string]any{}
		for _, mode := range []string{"keep", "recalculate"} {
			r := previews[mode]
			outcomes[mode] = map[string]any{"quantity": r.Quantity, "stock": decimalFloat(r.Totals[id]), "remaining": decimalFloat(r.Remaining[id]), "fits": fits[mode]}
		}
		rows = append(rows, map[string]any{"property_id": id, "from": decimalFloat(prev.Norm), "to": decimalFloat(newNorm[id]), "current": decimalFloat(stock.Total(c.OldQuantity, prev.Norm, rem)), "outcomes": outcomes})
	}
	return &store.NormPrompt{Rows: rows}
}
func (d *DB) recordItemQuantityChange(ctx context.Context, tx *sql.Tx, actor int64, x store.ItemView, before, after int64) error {
	if before == after {
		return nil
	}
	direction := "replenish"
	delta := after - before
	if delta < 0 {
		direction = "writeoff"
		delta = -delta
	}
	comment := "Изменение количества"
	_, err := d.recordMovement(ctx, tx, actor, direction, &comment, nil, []store.MovementRow{{ItemID: &x.ID, OwnerID: x.OwnerID, ItemTitle: x.Title, Quantity: delta, Before: &before, After: &after}})
	return err
}
func (d *DB) recordNormCorrection(ctx context.Context, tx *sql.Tx, actor int64, x store.ItemView, old partialConfig, result stock.NormResult, before int64) error {
	rows := map[string][]store.MovementRow{}
	for _, p := range old.Settings {
		next, ok := result.Totals[p.PropertyID]
		if !ok {
			continue
		}
		rem := p.Norm
		if p.Remaining != nil {
			rem = *p.Remaining
		}
		prev := stock.Total(before, p.Norm, rem)
		cmp := next.Cmp(prev)
		if cmp == 0 {
			continue
		}
		direction := "replenish"
		amount := next.Sub(prev)
		if cmp < 0 {
			direction = "writeoff"
			amount = prev.Sub(next)
		}
		a, err := amount.Float64()
		if err != nil {
			return err
		}
		b, err := prev.Float64()
		if err != nil {
			return err
		}
		n, err := next.Float64()
		if err != nil {
			return err
		}
		property, title := p.PropertyID, old.Titles[p.PropertyID]
		rows[direction] = append(rows[direction], store.MovementRow{ItemID: &x.ID, OwnerID: x.OwnerID, ItemTitle: x.Title, Before: &before, After: &result.Quantity, PropertyID: &property, PropertyTitle: &title, Amount: &a, PropertyBefore: &b, PropertyAfter: &n})
	}
	// Unlike the legacy mixed-sign correction, each operation has one true
	// direction, so a future reversal can use the inverse delta safely.
	comment := "Корректировка: смена нормы"
	for _, direction := range []string{"writeoff", "replenish"} {
		if len(rows[direction]) > 0 {
			if _, err := d.recordMovement(ctx, tx, actor, direction, &comment, nil, rows[direction]); err != nil {
				return err
			}
		}
	}
	return nil
}
func (d *DB) UpdateItem(ctx context.Context, actor, id int64, patch store.ItemUpdate, ip, agent string) (store.ItemView, error) {
	var empty store.ItemView
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return empty, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return empty, err
	}
	before, err := d.item(ctx, tx, actor, id)
	if err != nil {
		return empty, err
	}
	rights, err := d.itemRights(ctx, tx, actor, before)
	if err != nil {
		return empty, err
	}
	if !slices.Contains(rights, "edit") {
		return empty, store.ErrForbidden
	}
	old, err := d.loadPartialConfig(ctx, tx, id)
	if err != nil {
		return empty, err
	}
	x := before
	v := patch.Values
	has := func(k string) bool { return patch.Present[k] }
	if has("title") {
		x.Title = v.Title
	}
	if has("title_print") {
		x.TitlePrint = v.TitlePrint
	}
	if has("store_id") {
		if !reflect.DeepEqual(before.StoreID, v.StoreID) {
			if err = d.itemDestination(ctx, tx, actor, v.StoreID); err != nil {
				return empty, err
			}
		}
		x.StoreID = v.StoreID
	}
	if has("category_id") {
		if err = d.checkItemCatalog(ctx, tx, actor, "category", v.CategoryID); err != nil {
			return empty, err
		}
		x.CategoryID = v.CategoryID
	}
	if has("vendor_id") {
		if err = d.checkItemCatalog(ctx, tx, actor, "vendor", v.VendorID); err != nil {
			return empty, err
		}
		x.VendorID = v.VendorID
	}
	if has("release_code_on_writeoff") {
		x.ReleaseCode = v.ReleaseCode
	}
	if has("quantity") && !before.ReleaseCode && !x.ReleaseCode {
		if v.Quantity != nil && *v.Quantity < 0 {
			return empty, store.ErrInvalidQuantity
		}
		if len(old.Settings) > 0 && effectiveQuantity(v.Quantity) != effectiveQuantity(before.Quantity) {
			return empty, store.ErrPartialQuantity
		}
		if len(old.Settings) == 0 {
			x.Quantity = v.Quantity
		}
	}
	p := d.Placeholder
	if has("properties") {
		values, err := d.normalizeItemProperties(ctx, tx, actor, v.Properties)
		if err != nil {
			return empty, err
		}
		if err = d.replaceItemProperties(ctx, tx, id, values); err != nil {
			return empty, err
		}
	}
	if has("partial_properties") {
		if _, err = tx.ExecContext(ctx, "DELETE FROM item_partial_property WHERE item_id="+p(1), id); err != nil {
			return empty, err
		}
		if err = d.createPartialSettings(ctx, tx, actor, id, v.Partial); err != nil {
			return empty, err
		}
		if _, err = tx.ExecContext(ctx, "DELETE FROM item_partial_remaining WHERE item_id="+d.numbered(1)+" AND NOT EXISTS(SELECT 1 FROM item_partial_property s WHERE s.item_id="+d.numbered(1)+" AND s.property_id=item_partial_remaining.property_id)", id); err != nil {
			return empty, err
		}
	}
	next, err := d.loadPartialConfig(ctx, tx, id)
	if err != nil {
		return empty, err
	}
	x.PartialWriteoff = len(next.Settings) > 0
	if x.PartialWriteoff && x.ReleaseCode {
		return empty, store.ErrPartialSettings
	}
	if !x.PartialWriteoff && (len(patch.Decisions) > 0 || patch.ActualQuantity != nil || len(patch.ActualTotals) > 0) {
		return empty, store.ErrPartialSettings
	}
	var normResult stock.NormResult
	if x.PartialWriteoff {
		base := effectiveQuantity(before.Quantity)
		if len(old.Settings) == 0 {
			base = effectiveQuantity(x.Quantity)
		}
		c := stock.NormChange{OldQuantity: base, Old: old.Settings, Decisions: patch.Decisions, ActualQuantity: patch.ActualQuantity, ActualTotals: patch.ActualTotals}
		for _, s := range next.Settings {
			c.New = append(c.New, stock.NormSetting{PropertyID: s.PropertyID, Norm: s.Norm, FullReason: s.FullReason})
		}
		normResult, err = stock.PlanNormChange(c)
		var need *stock.NormDecisionRequired
		if errors.As(err, &need) {
			return empty, normPrompt(c, need)
		}
		if err != nil {
			return empty, store.ErrPartialSettings
		}
		if normResult.Quantity != effectiveQuantity(x.Quantity) || len(patch.Decisions) > 0 {
			x.Quantity = &normResult.Quantity
		}
		if has("properties") || has("partial_properties") || len(patch.Decisions) > 0 {
			if err = d.writeRemainders(ctx, tx, id, normResult); err != nil {
				return empty, err
			}
		}
	}
	if has("codes") || has("code") {
		if err = d.syncItemCodes(ctx, tx, actor, id, x.ReleaseCode, v.Codes); err != nil {
			return empty, err
		}
	}
	if x.ReleaseCode {
		var n int64
		if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM code WHERE item_id="+p(1), id).Scan(&n); err != nil {
			return empty, err
		}
		x.Quantity = &n
	}
	changes := map[string]any{}
	a, b := itemSnapshot(before), itemSnapshot(x)
	for _, k := range []string{"title", "title_print", "store_id", "category_id", "vendor_id", "quantity", "release_code_on_writeoff", "partial_writeoff"} {
		if !reflect.DeepEqual(a[k], b[k]) {
			changes[k] = []any{a[k], b[k]}
		}
	}
	if len(changes) > 0 || has("properties") || has("partial_properties") || has("codes") || has("code") || len(patch.Decisions) > 0 {
		stmt := "UPDATE item SET title=" + p(1) + ",title_print=" + p(2) + ",store_id=" + p(3) + ",category_id=" + p(4) + ",vendor_id=" + p(5) + ",quantity=" + p(6) + ",release_code_on_writeoff=" + p(7) + ",partial_writeoff=" + p(8) + ",updated_at=" + p(9) + " WHERE id=" + p(10)
		if _, err = tx.ExecContext(ctx, stmt, x.Title, x.TitlePrint, x.StoreID, x.CategoryID, x.VendorID, x.Quantity, x.ReleaseCode, x.PartialWriteoff, nowSQL(), id); err != nil {
			return empty, err
		}
		if len(patch.Decisions) > 0 {
			changes["partial_norms"] = patch.Decisions
		}
		if has("properties") {
			changes["properties_changed"] = true
		}
		if has("partial_properties") {
			changes["partial_settings_changed"] = true
		}
		if has("codes") || has("code") {
			changes["codes_changed"] = true
		}
		if err = d.entityAudit(ctx, tx, "item", "updated", actor, x.OwnerID, id, ip, agent, map[string]any{"changes": changes}); err != nil {
			return empty, err
		}
	}
	if len(old.Settings) == 0 && !x.PartialWriteoff {
		if err = d.recordItemQuantityChange(ctx, tx, actor, x, effectiveQuantity(before.Quantity), effectiveQuantity(x.Quantity)); err != nil {
			return empty, err
		}
	} else if x.PartialWriteoff && len(old.Settings) > 0 && len(patch.Decisions) > 0 {
		if err = d.recordNormCorrection(ctx, tx, actor, x, old, normResult, effectiveQuantity(before.Quantity)); err != nil {
			return empty, err
		}
	}
	x, err = d.item(ctx, tx, actor, id)
	if err != nil {
		return empty, err
	}
	x, err = d.hydrateItem(ctx, tx, actor, x, true)
	if err != nil {
		return empty, err
	}
	x.Conflicts, err = d.itemConflicts(ctx, tx, actor, id)
	if err != nil {
		return empty, err
	}
	return x, tx.Commit()
}
