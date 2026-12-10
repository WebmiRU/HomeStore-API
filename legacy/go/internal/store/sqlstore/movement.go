package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"math"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.MovementRepository = (*DB)(nil)

func movementTime(t sql.NullTime) *string {
	if !t.Valid {
		return nil
	}
	s := t.Time.UTC().Format("2006-01-02T15:04:05-07:00")
	return &s
}
func floatPtr(n sql.NullFloat64) *float64 {
	if !n.Valid {
		return nil
	}
	return &n.Float64
}
func (d *DB) movementCondition(actor int64, f store.MovementFilter) (string, []any) {
	args := []any{actor}
	where := []string{"EXISTS(SELECT 1 FROM stock_operation_item own WHERE own.operation_id=o.id AND own.owner_id=" + d.numbered(1) + ")"}
	add := func(v any) string { args = append(args, v); return d.numbered(len(args)) }
	if f.Direction != "" {
		where = append(where, "o.direction="+add(f.Direction))
	}
	if f.Comment != "" {
		// PG native ILIKE; SQLite's LIKE is case-insensitive for ASCII.
		op := " LIKE "
		if d.dialect == store.Postgres {
			op = " ILIKE "
		}
		where = append(where, "o.comment"+op+add("%"+f.Comment+"%"))
	}
	if f.ItemID != nil {
		where = append(where, "EXISTS(SELECT 1 FROM stock_operation_item filtered WHERE filtered.operation_id=o.id AND filtered.item_id="+add(*f.ItemID)+")")
	}
	if f.From != "" {
		where = append(where, "o.created_at>="+add(f.From))
	}
	if f.To != "" {
		where = append(where, "o.created_at<="+add(f.To))
	}
	if f.OnlyReversals {
		where = append(where, "o.reversed_operation_id IS NOT NULL")
	}
	if f.OnlyReversed {
		where = append(where, "o.reversed_at IS NOT NULL")
	}
	if f.OnlyActive {
		where = append(where, "o.reversed_at IS NULL")
	}
	return strings.Join(where, " AND "), args
}

const movementSelect = "SELECT o.id,o.direction,o.comment,o.user_id,o.reversed_operation_id,o.reversed_at,o.created_at,u.id,u.name FROM stock_operation o LEFT JOIN \"user\" u ON u.id=o.user_id AND u.deleted_at IS NULL WHERE "

func scanMovement(s scanner) (map[string]any, error) {
	var id int64
	var direction string
	var comment, name sql.NullString
	var user, source, author sql.NullInt64
	var reversed, created sql.NullTime
	err := s.Scan(&id, &direction, &comment, &user, &source, &reversed, &created, &author, &name)
	if errors.Is(err, sql.ErrNoRows) {
		return nil, store.ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	var a any
	if author.Valid {
		a = map[string]any{"id": author.Int64, "name": name.String}
	}
	label := "Списание"
	if direction == "replenish" {
		label = "Пополнение"
	}
	return map[string]any{"id": id, "direction": direction, "direction_label": label, "comment": stringPtr(comment), "user_id": intPtr(user), "author": a, "reversed_operation_id": intPtr(source), "reversed_at": movementTime(reversed), "is_reversal": source.Valid, "is_reversed": reversed.Valid, "created_at": movementTime(created)}, nil
}
func (d *DB) movementRows(ctx context.Context, q rowQuerier, actor, id int64) ([]map[string]any, error) {
	stmt := "SELECT r.id,r.item_id,r.item_title,r.source_row_id,r.quantity,r.reversed_quantity,r.before,r.after,r.property_id,r.property_title,r.amount,r.property_before,r.property_after,r.reversed_amount,r.released_code_id,c.code FROM stock_operation_item r LEFT JOIN code c ON c.id=r.released_code_id AND " + d.visibleCode("c", 1) + " WHERE r.operation_id=" + d.numbered(2) + " ORDER BY r.id"
	rows, err := q.QueryContext(ctx, stmt, actor, id)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := []map[string]any{}
	for rows.Next() {
		var id, quantity, reversed int64
		var title string
		var item, source, before, after, property, released sql.NullInt64
		var propertyTitle, code sql.NullString
		var amount, propertyBefore, propertyAfter sql.NullFloat64
		var reversedAmount float64
		if err = rows.Scan(&id, &item, &title, &source, &quantity, &reversed, &before, &after, &property, &propertyTitle, &amount, &propertyBefore, &propertyAfter, &reversedAmount, &released, &code); err != nil {
			return nil, err
		}
		var remaining any = max(int64(0), quantity-reversed)
		if amount.Valid {
			remaining = max(0.0, amount.Float64-reversedAmount)
		}
		out = append(out, map[string]any{"id": id, "item_id": intPtr(item), "item_title": title, "source_row_id": intPtr(source), "quantity": quantity, "reversed_quantity": reversed, "remaining": remaining, "before": intPtr(before), "after": intPtr(after), "is_returned": reversed > 0 || reversedAmount > 0, "is_partial": amount.Valid, "property_id": intPtr(property), "property_title": stringPtr(propertyTitle), "amount": floatPtr(amount), "property_before": floatPtr(propertyBefore), "property_after": floatPtr(propertyAfter), "reversed_amount": reversedAmount, "released_code_id": intPtr(released), "released_code": stringPtr(code)})
	}
	return out, rows.Err()
}
func (d *DB) Movement(ctx context.Context, actor, id int64) (map[string]any, error) {
	condition, args := d.movementCondition(actor, store.MovementFilter{})
	m, err := scanMovement(d.SQL.QueryRowContext(ctx, movementSelect+condition+" AND o.id="+d.numbered(2), append(args, id)...))
	if err != nil {
		return nil, err
	}
	m["rows"], err = d.movementRows(ctx, d.SQL, actor, id)
	return m, err
}
func (d *DB) Movements(ctx context.Context, actor int64, f store.MovementFilter) ([]map[string]any, int64, error) {
	condition, args := d.movementCondition(actor, f)
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM stock_operation o WHERE "+condition, args...).Scan(&total); err != nil {
		return nil, 0, err
	}
	stmt := movementSelect + condition + " ORDER BY o.created_at DESC,o.id DESC"
	if f.Limit > 0 {
		stmt += " LIMIT " + d.numbered(len(args)+1) + " OFFSET " + d.numbered(len(args)+2)
		args = append(args, f.Limit, f.Offset)
	}
	rows, err := d.SQL.QueryContext(ctx, stmt, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	out := []map[string]any{}
	for rows.Next() {
		m, err := scanMovement(rows)
		if err != nil {
			return nil, 0, err
		}
		out = append(out, m)
	}
	if err = rows.Err(); err != nil {
		return nil, 0, err
	}
	rows.Close()
	for _, m := range out {
		m["rows"], err = d.movementRows(ctx, d.SQL, actor, m["id"].(int64))
		if err != nil {
			return nil, 0, err
		}
	}
	return out, total, nil
}
func (d *DB) MovementSummary(ctx context.Context, actor int64, f store.MovementFilter) (map[string]any, error) {
	condition, args := d.movementCondition(actor, f)
	m := map[string]any{}
	for _, direction := range []string{"writeoff", "replenish"} {
		var operations, units int64
		q := "SELECT count(DISTINCT o.id),COALESCE(sum(r.quantity),0) FROM stock_operation o JOIN stock_operation_item r ON r.operation_id=o.id WHERE " + condition + " AND o.direction=" + d.numbered(len(args)+1)
		bound := append(append([]any{}, args...), direction)
		if err := d.SQL.QueryRowContext(ctx, q, bound...).Scan(&operations, &units); err != nil {
			return nil, err
		}
		m[direction] = map[string]int64{"operations": operations, "units": units}
	}
	var reversed, reversals int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(CASE WHEN o.reversed_at IS NOT NULL THEN 1 END),count(CASE WHEN o.reversed_operation_id IS NOT NULL THEN 1 END) FROM stock_operation o WHERE "+condition, args...).Scan(&reversed, &reversals); err != nil {
		return nil, err
	}
	m["reversed"] = reversed
	m["reversals"] = reversals
	return m, nil
}

// recordMovement writes the journal, not the stock delta. Call only inside
// the transaction that changes the item and its dependent rows.
func (d *DB) recordMovement(ctx context.Context, tx *sql.Tx, actor int64, direction string, comment *string, reversal *int64, rows []store.MovementRow) (int64, error) {
	if direction != "replenish" && direction != "writeoff" || len(rows) == 0 {
		return 0, errors.New("invalid movement")
	}
	for _, r := range rows {
		if r.Quantity < 0 || r.Amount == nil && r.Quantity == 0 || r.Amount != nil && (*r.Amount <= 0 || math.IsNaN(*r.Amount) || math.IsInf(*r.Amount, 0)) {
			return 0, errors.New("invalid movement row")
		}
	}
	p := d.numbered
	var id int64
	stmt := "INSERT INTO stock_operation(user_id,direction,comment,reversed_operation_id,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id"
	if err := tx.QueryRowContext(ctx, stmt, actor, direction, comment, reversal).Scan(&id); err != nil {
		return 0, err
	}
	params := []string{}
	for i := 1; i <= 13; i++ {
		params = append(params, p(i))
	}
	stmt = "INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,source_row_id,quantity,before,after,released_code_id,property_id,property_title,amount,property_before,property_after,created_at,updated_at) VALUES (" + strings.Join(params, ",") + "," + p(14) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP)"
	for _, r := range rows {
		if _, err := tx.ExecContext(ctx, stmt, id, r.ItemID, r.OwnerID, r.ItemTitle, r.SourceRowID, r.Quantity, r.Before, r.After, r.ReleasedCodeID, r.PropertyID, r.PropertyTitle, r.Amount, r.PropertyBefore, r.PropertyAfter); err != nil {
			return 0, err
		}
	}
	return id, nil
}
