package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"fmt"
	"math"
	"net"
	"regexp"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var _ store.OperationRepository = (*DB)(nil)
var bareCode = regexp.MustCompile("^[0-9a-fA-F]{32}$")
var dashedCode = regexp.MustCompile("^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$")

func codeCandidates(code string) []string {
	code = strings.TrimSpace(code)
	out := []string{code}
	if !bareCode.MatchString(code) && !dashedCode.MatchString(code) {
		return out
	}
	b := strings.ToLower(strings.ReplaceAll(code, "-", ""))
	for _, c := range []string{b, b[:8] + "-" + b[8:12] + "-" + b[12:16] + "-" + b[16:20] + "-" + b[20:]} {
		if !slices.Contains(out, c) {
			out = append(out, c)
		}
	}
	return out
}
func operationInvalid(format string, args ...any) error {
	return &store.OperationValidation{Message: fmt.Sprintf(format, args...)}
}

type codeMatch struct{ ID, ItemID int64 }

func (d *DB) resolveOperationCode(ctx context.Context, tx *sql.Tx, actor int64, input store.OperationInput) (codeMatch, error) {
	args := []any{actor}
	params := []string{}
	for _, c := range codeCandidates(input.Code) {
		args = append(args, c)
		params = append(params, d.numbered(len(args)))
	}
	query := "SELECT c.id,c.item_id,c.store_id FROM code c WHERE c.code IN (" + strings.Join(params, ",") + ") AND ((EXISTS(SELECT 1 FROM item i WHERE i.id=c.item_id AND i.deleted_at IS NULL AND " + d.visibleItem("i", 1) + ")) OR (EXISTS(SELECT 1 FROM store s WHERE s.id=c.store_id AND s.deleted_at IS NULL AND " + d.visibleStore("s", 1) + "))) ORDER BY CASE WHEN c.user_id=" + d.numbered(1) + " THEN 0 ELSE 1 END,c.sort,c.id DESC"
	rows, err := tx.QueryContext(ctx, query, args...)
	if err != nil {
		return codeMatch{}, err
	}
	defer rows.Close()
	matches := map[int64]codeMatch{}
	for rows.Next() {
		var id int64
		var item, storage sql.NullInt64
		if err = rows.Scan(&id, &item, &storage); err != nil {
			return codeMatch{}, err
		}
		if storage.Valid {
			return codeMatch{}, operationInvalid("Хранилище нельзя списать или пополнить")
		}
		if item.Valid {
			if _, ok := matches[item.Int64]; !ok {
				matches[item.Int64] = codeMatch{id, item.Int64}
			}
		}
	}
	if err = rows.Err(); err != nil {
		return codeMatch{}, err
	}
	if len(matches) == 0 {
		return codeMatch{}, operationInvalid("Код \"%s\" не найден или недоступен", input.Code)
	}
	if input.ItemID != nil {
		if m, ok := matches[*input.ItemID]; ok {
			return m, nil
		}
		return codeMatch{}, operationInvalid("Код не принадлежит выбранному предмету")
	}
	if len(matches) > 1 {
		return codeMatch{}, operationInvalid("Код \"%s\" привязан к нескольким предметам — укажите конкретный предмет", input.Code)
	}
	for _, m := range matches {
		return m, nil
	}
	return codeMatch{}, store.ErrNotFound
}
func (d *DB) updateQuantity(ctx context.Context, tx *sql.Tx, id, quantity int64) error {
	p := d.Placeholder
	_, err := tx.ExecContext(ctx, "UPDATE item SET quantity="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2), quantity, id)
	return err
}
func (d *DB) applyOrdinaryDelta(ctx context.Context, tx *sql.Tx, x store.ItemView, quantity int64, writeoff bool, releaseID *int64) (store.MovementRow, error) {
	before := effectiveQuantity(x.Quantity)
	after := before
	if quantity <= 0 {
		return store.MovementRow{}, operationInvalid("Количество должно быть больше нуля")
	}
	if writeoff {
		if before < quantity {
			return store.MovementRow{}, operationInvalid("Недостаточно количества у предмета \"%s\" (в наличии %d)", x.Title, before)
		}
		after -= quantity
	} else {
		if before > math.MaxInt64-quantity {
			return store.MovementRow{}, operationInvalid("Превышено допустимое количество")
		}
		after += quantity
	}
	if x.ReleaseCode {
		if !writeoff {
			return store.MovementRow{}, store.ErrCodedReplenishment
		}
		if releaseID == nil || quantity != 1 {
			return store.MovementRow{}, operationInvalid("Для списания единицы нужен её код")
		}
		p := d.Placeholder
		res, err := tx.ExecContext(ctx, "UPDATE code SET item_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id="+p(1)+" AND item_id="+p(2), *releaseID, x.ID)
		if err != nil {
			return store.MovementRow{}, err
		}
		n, err := res.RowsAffected()
		if err != nil {
			return store.MovementRow{}, err
		}
		if n != 1 {
			return store.MovementRow{}, operationInvalid("Код уже списан")
		}
		var count int64
		if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM code WHERE item_id="+p(1), x.ID).Scan(&count); err != nil {
			return store.MovementRow{}, err
		}
		if count != after {
			return store.MovementRow{}, operationInvalid("Количество не совпадает с числом кодов")
		}
	}
	if err := d.updateQuantity(ctx, tx, x.ID, after); err != nil {
		return store.MovementRow{}, err
	}
	return store.MovementRow{ItemID: &x.ID, OwnerID: x.OwnerID, ItemTitle: x.Title, Quantity: quantity, Before: &before, After: &after, ReleasedCodeID: releaseID}, nil
}
func (d *DB) applyPartialDelta(ctx context.Context, tx *sql.Tx, x store.ItemView, c partialConfig, parts []store.OperationPart, writeoff bool) ([]store.MovementRow, error) {
	amounts := map[int64]stock.Decimal{}
	for _, p := range parts {
		if _, ok := amounts[p.PropertyID]; ok {
			return nil, operationInvalid("Свойство с id %d указано дважды — объедините расход в одну сумму", p.PropertyID)
		}
		amounts[p.PropertyID] = p.Amount
	}
	for id, amount := range amounts {
		if amount.Cmp(stock.Int(0)) <= 0 {
			return nil, operationInvalid("Расход должен быть больше нуля")
		}
		if writeoff {
			amounts[id] = stock.Int(0).Sub(amount)
		}
	}
	return d.applyPartialChanges(ctx, tx, x, c, parts, amounts)
}
func (d *DB) applyPartialChanges(ctx context.Context, tx *sql.Tx, x store.ItemView, c partialConfig, parts []store.OperationPart, amounts map[int64]stock.Decimal) ([]store.MovementRow, error) {
	before := effectiveQuantity(x.Quantity)
	state, err := stock.ApplySignedPartialBatch(before, c.Settings, amounts)
	if err != nil {
		return nil, operationInvalid("Предмет «%s»: %s", x.Title, err.Error())
	}
	if err = d.writeRemainders(ctx, tx, x.ID, stock.NormResult{Quantity: state.Quantity, Remaining: state.Remaining}); err != nil {
		return nil, err
	}
	if err = d.updateQuantity(ctx, tx, x.ID, state.Quantity); err != nil {
		return nil, err
	}
	byID := map[int64]stock.PartialSetting{}
	for _, s := range c.Settings {
		byID[s.PropertyID] = s
	}
	out := []store.MovementRow{}
	delta := state.Quantity - before
	if delta < 0 {
		delta = -delta
	}
	for i, p := range parts {
		s := byID[p.PropertyID]
		old := s.Norm
		if s.Remaining != nil {
			old = *s.Remaining
		}
		absolute := amounts[p.PropertyID]
		if absolute.Cmp(stock.Int(0)) < 0 {
			absolute = stock.Int(0).Sub(absolute)
		}
		amount, err := absolute.Float64()
		if err != nil {
			return nil, err
		}
		b, err := stock.Total(before, s.Norm, old).Float64()
		if err != nil {
			return nil, err
		}
		a, err := stock.Total(state.Quantity, s.Norm, state.Remaining[p.PropertyID]).Float64()
		if err != nil {
			return nil, err
		}
		id, title := p.PropertyID, c.Titles[p.PropertyID]
		quantity := int64(0)
		if i == len(parts)-1 {
			quantity = delta
		}
		out = append(out, store.MovementRow{ItemID: &x.ID, OwnerID: x.OwnerID, ItemTitle: x.Title, Quantity: quantity, Before: &before, After: &state.Quantity, PropertyID: &id, PropertyTitle: &title, Amount: &amount, PropertyBefore: &b, PropertyAfter: &a})
	}
	return out, nil
}
func (d *DB) operationAudit(ctx context.Context, tx *sql.Tx, actor, id int64, direction string, comment *string, ip, agent string, rows []store.MovementRow, codes []string) error {
	p := d.Placeholder
	address := any(nil)
	if net.ParseIP(ip) != nil {
		address = ip
	}
	ipParam := p(6)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	runes := []rune(agent)
	if len(runes) > 512 {
		agent = string(runes[:512])
	}
	stmt := "INSERT INTO audit_log(actor_id,owner_id,item_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	for i, r := range rows {
		m := map[string]any{"code": codes[i], "title": r.ItemTitle, "delta": *r.After - *r.Before, "before": r.Before, "after": r.After, "property_id": r.PropertyID, "property_title": r.PropertyTitle, "amount": r.Amount, "property_before": r.PropertyBefore, "property_after": r.PropertyAfter, "operation_id": id, "comment": comment, "entity_type": "item", "entity_id": r.ItemID}
		data, err := json.Marshal(m)
		if err != nil {
			return err
		}
		rowDirection := direction
		if r.PropertyBefore != nil && r.PropertyAfter != nil {
			if *r.PropertyAfter < *r.PropertyBefore {
				rowDirection = "writeoff"
			} else if *r.PropertyAfter > *r.PropertyBefore {
				rowDirection = "replenish"
			}
		} else if *r.After < *r.Before {
			rowDirection = "writeoff"
		} else if *r.After > *r.Before {
			rowDirection = "replenish"
		}
		if _, err = tx.ExecContext(ctx, stmt, actor, r.OwnerID, r.ItemID, "operation."+rowDirection, string(data), address, agent); err != nil {
			return err
		}
	}
	return nil
}
func (d *DB) operationView(ctx context.Context, tx *sql.Tx, actor, id int64, author bool) (map[string]any, error) {
	m, err := scanMovement(tx.QueryRowContext(ctx, movementSelect+"o.id="+d.Placeholder(1), id))
	if err != nil {
		return nil, err
	}
	if !author {
		delete(m, "author")
	}
	m["rows"], err = d.movementRows(ctx, tx, actor, id)
	return m, err
}
func (d *DB) ApplyOperation(ctx context.Context, actor int64, direction string, comment *string, input []store.OperationInput, ip, agent string) (store.OperationResult, error) {
	var out store.OperationResult
	if direction != "writeoff" && direction != "replenish" || len(input) == 0 {
		return out, operationInvalid("Некорректная операция")
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return out, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return out, err
	}
	writeoff := direction == "writeoff"
	journal := []store.MovementRow{}
	codes := []string{}
	applied := []map[string]any{}
	for _, r := range input {
		m, err := d.resolveOperationCode(ctx, tx, actor, r)
		if err != nil {
			return out, err
		}
		x, err := d.item(ctx, tx, actor, m.ItemID)
		if err != nil {
			return out, err
		}
		rights, err := d.itemRights(ctx, tx, actor, x)
		if err != nil {
			return out, err
		}
		if !slices.Contains(rights, "edit") {
			return out, store.ErrForbidden
		}
		c, err := d.loadPartialConfig(ctx, tx, x.ID)
		if err != nil {
			return out, err
		}
		var rows []store.MovementRow
		if len(c.Settings) > 0 {
			rows, err = d.applyPartialDelta(ctx, tx, x, c, r.Parts, writeoff)
		} else {
			if len(r.Parts) > 0 {
				return out, operationInvalid("Предмет \"%s\" не расходуется частями — списание штуками", x.Title)
			}
			n := r.Quantity
			var release *int64
			if x.ReleaseCode && writeoff {
				n = 1
				release = &m.ID
			}
			row, e := d.applyOrdinaryDelta(ctx, tx, x, n, writeoff, release)
			err = e
			rows = []store.MovementRow{row}
		}
		if err != nil {
			return out, err
		}
		for _, row := range rows {
			journal = append(journal, row)
			codes = append(codes, r.Code)
			result := map[string]any{"code": r.Code, "item_id": row.ItemID, "title": row.ItemTitle, "owner_id": row.OwnerID, "before": row.Before, "after": row.After, "delta": row.Quantity}
			if row.Amount != nil {
				result["delta"] = *row.After - *row.Before
				result["property_id"] = row.PropertyID
				result["property_title"] = row.PropertyTitle
				result["amount"] = row.Amount
				result["property_before"] = row.PropertyBefore
				result["property_after"] = row.PropertyAfter
				result["is_writeoff"] = writeoff
			} else {
				result["released_code_id"] = row.ReleasedCodeID
			}
			applied = append(applied, result)
		}
	}
	id, err := d.recordMovement(ctx, tx, actor, direction, comment, nil, journal)
	if err != nil {
		return out, err
	}
	if err = d.operationAudit(ctx, tx, actor, id, direction, comment, ip, agent, journal, codes); err != nil {
		return out, err
	}
	out.Operation, err = d.operationView(ctx, tx, actor, id, false)
	if err != nil {
		return out, err
	}
	out.Rows = applied
	return out, tx.Commit()
}
