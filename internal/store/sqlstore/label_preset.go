package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"math"
	"reflect"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.LabelPresetRepository = (*DB)(nil)

func presetFields() []string {
	out := []string{"title", "barcode_position", "show_text", "font_id"}
	for _, f := range store.PresetNumericFields {
		out = append(out, f.Name)
	}
	return out
}
func presetSelect() string {
	fields := []string{"p.id", "p.user_id", "p.is_system", "p.created_at", "p.updated_at", "u.id", "u.name", "u.email", "f.id", "f.name", "f.key", "p.title", "p.barcode_position", "p.show_text", "p.font_id"}
	for _, field := range store.PresetNumericFields {
		fields = append(fields, "p."+field.Name)
	}
	return "SELECT " + strings.Join(fields, ",") + " FROM label_preset p LEFT JOIN \"user\" u ON u.id=p.user_id AND u.deleted_at IS NULL LEFT JOIN font f ON f.id=p.font_id WHERE p.deleted_at IS NULL AND (p.user_id="
}
func scanPreset(s scanner) (map[string]any, error) {
	var id int64
	var owner, userID, fontID, fontRef sql.NullInt64
	var system, show bool
	var created, updated sql.NullTime
	var userName, email, fontName, fontKey sql.NullString
	var title, position string
	values := make([]float64, len(store.PresetNumericFields))
	dest := []any{&id, &owner, &system, &created, &updated, &userID, &userName, &email, &fontID, &fontName, &fontKey, &title, &position, &show, &fontRef}
	for i := range values {
		dest = append(dest, &values[i])
	}
	err := s.Scan(dest...)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, store.ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	out := map[string]any{"id": id, "user_id": intPtr(owner), "title": title, "is_system": system, "deleted": false, "barcode_position": position, "show_text": show, "font_id": intPtr(fontRef), "created_at": timePtr(created), "updated_at": timePtr(updated), "font": nil}
	if userID.Valid {
		out["user"] = store.UserBrief{ID: userID.Int64, Name: userName.String, Email: email.String}
	}
	if fontID.Valid {
		out["font"] = map[string]any{"id": fontID.Int64, "name": fontName.String, "key": fontKey.String}
	}
	for i, f := range store.PresetNumericFields {
		out[f.Name] = values[i]
	}
	num := func(key string) float64 { return out[key].(float64) }
	// Historical presets permit oversized cells; layout still contains one
	// column/row. Clamp only overflow/corrupt non-finite arithmetic.
	count := func(space, cell float64) int64 {
		if cell <= 0 || math.IsNaN(space) || math.IsNaN(cell) {
			return 1
		}
		return int64(min(1e9, max(1, math.Floor(space/cell))))
	}
	cols := count(num("page_width")-num("page_margin_left")-num("page_margin_right"), num("cell_width"))
	rows := count(num("page_height")-num("page_margin_top")-num("page_margin_bottom"), num("cell_height"))
	out["columns"] = cols
	out["rows"] = rows
	out["labels_per_sheet"] = cols * rows
	return out, nil
}
func (d *DB) labelPreset(ctx context.Context, q queryer, actor, id int64) (map[string]any, error) {
	p := d.numbered
	return scanPreset(q.QueryRowContext(ctx, presetSelect()+p(1)+" OR p.is_system=true) AND p.id="+p(2), actor, id))
}
func (d *DB) LabelPreset(ctx context.Context, actor, id int64) (map[string]any, error) {
	return d.labelPreset(ctx, d.SQL, actor, id)
}
func (d *DB) LabelPresets(ctx context.Context, actor, limit, offset int64) ([]map[string]any, int64, error) {
	p := d.numbered
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM label_preset WHERE deleted_at IS NULL AND (user_id="+p(1)+" OR is_system=true)", actor).Scan(&total); err != nil {
		return nil, 0, err
	}
	rows, err := d.SQL.QueryContext(ctx, presetSelect()+p(1)+" OR p.is_system=true) ORDER BY p.id DESC LIMIT "+p(2)+" OFFSET "+p(3), actor, limit, offset)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	out := []map[string]any{}
	for rows.Next() {
		x, err := scanPreset(rows)
		if err != nil {
			return nil, 0, err
		}
		out = append(out, x)
	}
	return out, total, rows.Err()
}
func presetSnapshot(x map[string]any) map[string]any {
	out := map[string]any{"id": x["id"], "user_id": x["user_id"], "is_system": x["is_system"], "created_at": dbTimestamp(x["created_at"].(*string)), "updated_at": dbTimestamp(x["updated_at"].(*string)), "deleted_at": nil}
	for _, f := range presetFields() {
		out[f] = x[f]
	}
	return out
}
func (d *DB) SaveLabelPreset(ctx context.Context, actor, id int64, patch map[string]any, ip, agent string) (map[string]any, error) {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return nil, err
	}
	var before map[string]any
	if id != 0 {
		before, err = d.labelPreset(ctx, tx, actor, id)
		if err != nil {
			return nil, err
		}
		if before["is_system"] == true {
			return nil, store.ErrPresetSystem
		}
	}
	p := d.numbered
	if title, ok := patch["title"]; ok {
		var n int64
		if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM label_preset WHERE title="+p(1)+" AND id<>"+p(2)+" AND deleted_at IS NULL AND (user_id="+p(3)+" OR is_system=true)", title, id, actor).Scan(&n); err != nil {
			return nil, err
		}
		if n > 0 {
			return nil, store.ErrPresetTitle
		}
	}
	if font, ok := patch["font_id"]; ok && font != nil {
		var n int64
		err = tx.QueryRowContext(ctx, "SELECT id FROM font WHERE id="+p(1), font).Scan(&n)
		if errors.Is(err, sql.ErrNoRows) {
			return nil, &store.ReferenceError{Field: "font_id", ID: font.(int64)}
		}
		if err != nil {
			return nil, err
		}
	}
	fields, params, assignments := []string{}, []string{}, []string{}
	args := []any{}
	for _, f := range presetFields() {
		if v, ok := patch[f]; ok {
			fields = append(fields, f)
			args = append(args, v)
			params = append(params, p(len(args)))
			assignments = append(assignments, f+"="+p(len(args)))
		}
	}
	created := id == 0
	if created {
		args = append(args, actor)
		fields = append(fields, "user_id", "created_at", "updated_at")
		params = append(params, p(len(args)), "CURRENT_TIMESTAMP", "CURRENT_TIMESTAMP")
		stmt := "INSERT INTO label_preset(" + strings.Join(fields, ",") + ") VALUES(" + strings.Join(params, ",") + ") RETURNING id"
		if err = tx.QueryRowContext(ctx, stmt, args...).Scan(&id); err != nil {
			return nil, err
		}
	} else if len(args) > 0 {
		args = append(args, id)
		stmt := "UPDATE label_preset SET " + strings.Join(assignments, ",") + ",updated_at=CURRENT_TIMESTAMP WHERE id=" + p(len(args))
		if _, err = tx.ExecContext(ctx, stmt, args...); err != nil {
			return nil, err
		}
	}
	after, err := d.labelPreset(ctx, tx, actor, id)
	if err != nil {
		return nil, err
	}
	if created {
		if err = d.entityAudit(ctx, tx, "label_preset", "created", actor, &actor, id, ip, agent, map[string]any{"snapshot": presetSnapshot(after)}); err != nil {
			return nil, err
		}
	} else {
		a, b := presetSnapshot(before), presetSnapshot(after)
		changes := map[string]any{}
		for _, f := range presetFields() {
			if !reflect.DeepEqual(a[f], b[f]) {
				changes[f] = []any{a[f], b[f]}
			}
		}
		if len(changes) > 0 {
			if a["updated_at"] != b["updated_at"] {
				changes["updated_at"] = []any{a["updated_at"], b["updated_at"]}
			}
			if err = d.entityAudit(ctx, tx, "label_preset", "updated", actor, &actor, id, ip, agent, map[string]any{"changes": changes}); err != nil {
				return nil, err
			}
		}
	}
	return after, tx.Commit()
}
func (d *DB) DeleteLabelPreset(ctx context.Context, actor, id int64, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return err
	}
	x, err := d.labelPreset(ctx, tx, actor, id)
	if err != nil {
		return err
	}
	if x["is_system"] == true {
		return store.ErrPresetSystem
	}
	if _, err = tx.ExecContext(ctx, "UPDATE label_preset SET deleted_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id="+d.Placeholder(1), id); err != nil {
		return err
	}
	if err = d.entityAudit(ctx, tx, "label_preset", "deleted", actor, &actor, id, ip, agent, map[string]any{"snapshot": presetSnapshot(x)}); err != nil {
		return err
	}
	return tx.Commit()
}
