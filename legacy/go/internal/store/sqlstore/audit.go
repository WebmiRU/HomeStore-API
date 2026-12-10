package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"slices"
	"sort"
	"strings"
	"time"
)

var _ store.AuditRepository = (*DB)(nil)
var auditTypes = []string{"item", "store", "warehouse", "label_preset", "label_list", "access_grant", "user", "category", "property", "property_group", "dictionary", "dictionary_value", "unit", "vendor"}

func auditColumn(entity string) string {
	if entity == "user" {
		return "target_user_id"
	}
	return entity + "_id"
}
func (d *DB) auditEntityExpr() string {
	parts := []string{}
	for _, entity := range auditTypes {
		parts = append(parts, "WHEN a."+auditColumn(entity)+" IS NOT NULL THEN '"+entity+"'")
	}
	return "COALESCE(a.payload->>'entity_type',CASE " + strings.Join(parts, " ") + " ELSE NULL END)"
}
func (d *DB) auditWhere(actor int64, f store.AuditFilter) (string, []any, error) {
	args := []any{actor}
	add := func(v any) string { args = append(args, v); return d.numbered(len(args)) }
	terms := []string{"a.owner_id=" + d.numbered(1)}
	if f.Action != "" {
		terms = append(terms, "CAST(a.action AS text)="+add(f.Action))
	}
	if f.Actor != nil {
		terms = append(terms, "a.actor_id="+add(*f.Actor))
	}
	if f.Entity != "" {
		if !slices.Contains(auditTypes, f.Entity) {
			return "", nil, store.ErrNotFound
		}
		key := add(f.Entity)
		col := "a." + auditColumn(f.Entity)
		if f.EntityID == nil {
			terms = append(terms, "("+col+" IS NOT NULL OR a.payload->>'entity_type'="+key+")")
		} else {
			id := add(*f.EntityID)
			raw := add(fmt.Sprint(*f.EntityID))
			terms = append(terms, "("+col+"="+id+" OR (a.payload->>'entity_type'="+key+" AND CAST(a.payload->>'entity_id' AS text)="+raw+"))")
		}
	}
	if f.From != nil {
		terms = append(terms, "a.created_at>="+add(f.From.UTC().Format("2006-01-02 15:04:05")))
	}
	if f.To != nil {
		terms = append(terms, "a.created_at<="+add(f.To.UTC().Format("2006-01-02 15:04:05")))
	}
	return strings.Join(terms, " AND "), args, nil
}
func (d *DB) AuditEntries(ctx context.Context, actor int64, f store.AuditFilter, limit, offset int64) ([]map[string]any, int64, error) {
	where, args, err := d.auditWhere(actor, f)
	if err != nil {
		return nil, 0, err
	}
	var total int64
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log a WHERE "+where, args...).Scan(&total); err != nil {
		return nil, 0, err
	}
	cols := []string{}
	for _, e := range auditTypes {
		cols = append(cols, "a."+auditColumn(e))
	}
	stmt := "SELECT a.id,a.action,a.owner_id,a.payload,a.created_at,u.id,u.name,u.email," + strings.Join(cols, ",") + " FROM audit_log a LEFT JOIN \"user\" u ON u.id=a.actor_id AND u.deleted_at IS NULL WHERE " + where + " ORDER BY a.id DESC LIMIT " + d.numbered(len(args)+1) + " OFFSET " + d.numbered(len(args)+2)
	rows, err := d.SQL.QueryContext(ctx, stmt, append(args, limit, offset)...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	out := []map[string]any{}
	for rows.Next() {
		var id int64
		var owner, user sql.NullInt64
		var action string
		var raw, name, email sql.NullString
		var created sql.NullTime
		targets := make([]sql.NullInt64, len(auditTypes))
		dest := []any{&id, &action, &owner, &raw, &created, &user, &name, &email}
		for i := range targets {
			dest = append(dest, &targets[i])
		}
		if err = rows.Scan(dest...); err != nil {
			return nil, 0, err
		}
		var payload map[string]any
		if raw.Valid {
			if err = json.Unmarshal([]byte(raw.String), &payload); err != nil {
				return nil, 0, err
			}
		}
		var typ, entityID, who any
		for i, t := range targets {
			if t.Valid {
				typ = auditTypes[i]
				entityID = t.Int64
				break
			}
		}
		if v := payload["entity_type"]; v != nil {
			typ = v
		}
		if v := payload["entity_id"]; v != nil {
			entityID = v
		}
		// Older Laravel delete snapshots may include a password hash. Never return it.
		if s, ok := payload["snapshot"].(map[string]any); ok {
			delete(s, "password")
			delete(s, "remember_token")
		}
		if s, ok := payload["changes"].(map[string]any); ok {
			delete(s, "password")
			delete(s, "remember_token")
		}
		if user.Valid {
			who = store.UserBrief{ID: user.Int64, Name: name.String, Email: email.String}
		}
		out = append(out, map[string]any{"id": id, "action": action, "owner_id": intPtr(owner), "entity_type": typ, "entity_id": entityID, "actor": who, "payload": payload, "created_at": timePtr(created)})
	}
	return out, total, rows.Err()
}
func (d *DB) AuditStats(ctx context.Context, actor int64, f store.AuditFilter, groups []string, granularity string, tz int) ([]map[string]any, error) {
	where, args, err := d.auditWhere(actor, f)
	if err != nil {
		return nil, err
	}
	rows, err := d.SQL.QueryContext(ctx, "SELECT a.created_at,a.action,"+d.auditEntityExpr()+" FROM audit_log a WHERE "+where, args...)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	type key struct{ bucket, name string }
	counts := map[key]int64{}
	for rows.Next() {
		var at sql.NullTime
		var action string
		var entity sql.NullString
		if err = rows.Scan(&at, &action, &entity); err != nil {
			return nil, err
		}
		k := key{}
		if slices.Contains(groups, "day") && at.Valid {
			layout := "2006-01-02"
			if granularity == "hour" {
				layout = "2006-01-02 15:00"
			}
			k.bucket = at.Time.UTC().Add(time.Duration(tz) * time.Minute).Format(layout)
		}
		if slices.Contains(groups, "action") {
			k.name = action
		} else if slices.Contains(groups, "entity") {
			k.name = entity.String
			if k.name == "" {
				k.name = "none"
			}
		}
		counts[k]++
	}
	if err = rows.Err(); err != nil {
		return nil, err
	}
	keys := []key{}
	for k := range counts {
		keys = append(keys, k)
	}
	sort.Slice(keys, func(i, j int) bool {
		a, b := keys[i], keys[j]
		if a.bucket != b.bucket {
			return a.bucket < b.bucket
		}
		if counts[a] != counts[b] {
			return counts[a] > counts[b]
		}
		return a.name < b.name
	})
	out := []map[string]any{}
	for _, k := range keys {
		var bucket, name any
		if k.bucket != "" {
			bucket = k.bucket
		}
		if k.name != "" {
			name = k.name
		}
		out = append(out, map[string]any{"bucket": bucket, "key": name, "count": counts[k]})
	}
	return out, nil
}
func (d *DB) AuditPartialSummary(ctx context.Context, actor int64, f store.AuditFilter) ([]map[string]any, error) {
	where, args, err := d.auditWhere(actor, f)
	if err != nil {
		return nil, err
	}
	rows, err := d.SQL.QueryContext(ctx, "SELECT a.action,a.payload FROM audit_log a WHERE "+where+" AND a.action IN ('operation.replenish','operation.writeoff') ORDER BY a.id", args...)
	if err != nil {
		return nil, err
	}
	type aggregate struct {
		id                  int64
		title               *string
		writeoff, replenish float64
	}
	totals := map[int64]*aggregate{}
	order := []int64{}
	for rows.Next() {
		var action, raw string
		if err = rows.Scan(&action, &raw); err != nil {
			rows.Close()
			return nil, err
		}
		var p struct {
			PropertyID    int64
			PropertyTitle *string
			Amount        float64
		}
		var fields map[string]json.RawMessage
		if err = json.Unmarshal([]byte(raw), &fields); err != nil {
			rows.Close()
			return nil, err
		}
		_ = json.Unmarshal(fields["property_id"], &p.PropertyID)
		_ = json.Unmarshal(fields["property_title"], &p.PropertyTitle)
		_ = json.Unmarshal(fields["amount"], &p.Amount)
		if p.PropertyID <= 0 {
			continue
		}
		a := totals[p.PropertyID]
		if a == nil {
			a = &aggregate{id: p.PropertyID, title: p.PropertyTitle}
			totals[p.PropertyID] = a
			order = append(order, p.PropertyID)
		}
		if action == "operation.writeoff" {
			a.writeoff += p.Amount
		} else {
			a.replenish += p.Amount
		}
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return nil, err
	}
	out := []map[string]any{}
	for _, id := range order {
		a := totals[id]
		var title, short, full sql.NullString
		err = d.SQL.QueryRowContext(ctx, "SELECT p.title,u.title_short,u.title_full FROM property p LEFT JOIN unit u ON u.id=p.unit_id AND u.deleted_at IS NULL WHERE p.id="+d.numbered(1)+" AND p.user_id="+d.numbered(2)+" AND p.deleted_at IS NULL", id, actor).Scan(&title, &short, &full)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return nil, err
		}
		if title.Valid {
			a.title = stringPtr(title)
		}
		out = append(out, map[string]any{"property_id": id, "property_title": a.title, "unit_short": stringPtr(short), "unit_full": stringPtr(full), "writeoff": a.writeoff, "replenish": a.replenish})
	}
	return out, nil
}
func (d *DB) AuditBalance(ctx context.Context, actor int64, f store.AuditFilter) (map[string]any, error) {
	points := []map[string]any{}
	series := []map[string]any{}
	empty := map[string]any{"data": points, "series": series}
	if f.Entity != "item" || f.EntityID == nil {
		return empty, nil
	}
	args := []any{actor, *f.EntityID}
	where := "r.owner_id=" + d.numbered(1) + " AND r.item_id=" + d.numbered(2)
	if f.From != nil {
		args = append(args, f.From.UTC().Format("2006-01-02 15:04:05"))
		where += " AND o.created_at>=" + d.numbered(len(args))
	}
	if f.To != nil {
		args = append(args, f.To.UTC().Format("2006-01-02 15:04:05"))
		where += " AND o.created_at<=" + d.numbered(len(args))
	}
	// Historical events include originals and reversals. Dropping original
	// movements would falsely erase the real balance before the reversal.
	rows, err := d.SQL.QueryContext(ctx, "SELECT o.id,o.created_at,r.before,r.after,r.property_id,r.property_title,r.property_after FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id WHERE "+where+" ORDER BY o.created_at,o.id,r.id", args...)
	if err != nil {
		return nil, err
	}
	type event struct {
		at    string
		prop  int64
		title *string
		qty   float64
		order int
	}
	events := []event{}
	var operation int64
	var qtyBefore, qtyAfter sql.NullInt64
	var lastAt string
	seq := 0
	flush := func() {
		if qtyAfter.Valid && (!qtyBefore.Valid || qtyBefore.Int64 != qtyAfter.Int64) {
			events = append(events, event{at: lastAt, qty: float64(qtyAfter.Int64), order: seq})
			seq++
		}
		qtyBefore = sql.NullInt64{}
		qtyAfter = sql.NullInt64{}
	}
	for rows.Next() {
		var id int64
		var at sql.NullTime
		var before, after, property sql.NullInt64
		var title sql.NullString
		var amount sql.NullFloat64
		if err = rows.Scan(&id, &at, &before, &after, &property, &title, &amount); err != nil {
			rows.Close()
			return nil, err
		}
		if !at.Valid {
			continue
		}
		stamp := at.Time.UTC().Format("2006-01-02 15:04:05")
		if id != operation {
			flush()
			operation = id
			qtyBefore = before
			lastAt = stamp
		}
		if after.Valid {
			qtyAfter = after
		}
		if property.Valid && amount.Valid {
			events = append(events, event{at: stamp, prop: property.Int64, title: stringPtr(title), qty: amount.Float64, order: seq})
			seq++
		}
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return nil, err
	}
	flush()
	// Legacy norm changes may exist only in the audit payload, not movements.
	aw, aa, err := d.auditWhere(actor, store.AuditFilter{Entity: "item", EntityID: f.EntityID, Action: "item.updated", From: f.From, To: f.To})
	if err != nil {
		return nil, err
	}
	rows, err = d.SQL.QueryContext(ctx, "SELECT a.created_at,a.payload FROM audit_log a WHERE "+aw+" ORDER BY a.id", aa...)
	if err != nil {
		return nil, err
	}
	for rows.Next() {
		var at sql.NullTime
		var raw string
		if err = rows.Scan(&at, &raw); err != nil {
			rows.Close()
			return nil, err
		}
		var p struct {
			NormChange *struct {
				PropertyID    int64
				PropertyTitle *string
				Stock         *float64
			}
		}
		var fields map[string]json.RawMessage
		if json.Unmarshal([]byte(raw), &fields) == nil && fields["norm_change"] != nil {
			_ = json.Unmarshal(fields["norm_change"], &p.NormChange)
		}
		// Legacy JSON names use snake_case; decode explicitly.
		var change struct {
			PropertyID    int64
			PropertyTitle *string
			Stock         *float64
		}
		if b := fields["norm_change"]; b != nil {
			var m map[string]json.RawMessage
			_ = json.Unmarshal(b, &m)
			_ = json.Unmarshal(m["property_id"], &change.PropertyID)
			_ = json.Unmarshal(m["property_title"], &change.PropertyTitle)
			_ = json.Unmarshal(m["stock"], &change.Stock)
		}
		if at.Valid && change.PropertyID > 0 && change.Stock != nil {
			events = append(events, event{at: at.Time.UTC().Format("2006-01-02 15:04:05"), prop: change.PropertyID, title: change.PropertyTitle, qty: *change.Stock, order: seq})
			seq++
		}
	}
	err = rows.Err()
	rows.Close()
	if err != nil {
		return nil, err
	}
	sort.SliceStable(events, func(i, j int) bool {
		if events[i].at != events[j].at {
			return events[i].at < events[j].at
		}
		return events[i].order < events[j].order
	})
	last := map[int64]float64{}
	indices := map[int64]int{}
	for _, e := range events {
		if v, ok := last[e.prop]; ok && v == e.qty {
			continue
		}
		last[e.prop] = e.qty
		p := map[string]any{"at": e.at, "qty": e.qty}
		if e.prop == 0 {
			points = append(points, p)
			continue
		}
		i, ok := indices[e.prop]
		if !ok {
			title := fmt.Sprint(e.prop)
			if e.title != nil {
				title = *e.title
			}
			i = len(series)
			indices[e.prop] = i
			series = append(series, map[string]any{"property_id": e.prop, "title": title, "points": []map[string]any{}})
		}
		series[i]["points"] = append(series[i]["points"].([]map[string]any), p)
	}
	return map[string]any{"data": points, "series": series}, nil
}
