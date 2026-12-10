package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"math"
	"slices"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

type reverseSource struct {
	ID                              int64
	Item, Owner, Property, Released sql.NullInt64
	Title                           string
	Quantity, ReversedQuantity      int64
	Amount                          sql.NullFloat64
	ReversedAmount                  float64
	Selection                       store.ReverseSelection
	Writeoff                        bool
}

func (d *DB) restoreReleasedCode(ctx context.Context, tx *sql.Tx, x store.ItemView, r reverseSource) error {
	if !r.Released.Valid || r.Selection.Quantity != 1 {
		return operationInvalid("Для возврата предмета по коду нужен свободный исходный код")
	}
	p := d.numbered
	query := "UPDATE code SET item_id=" + p(1) + ",sort=(SELECT COALESCE(max(c.sort),0)+1 FROM code c WHERE c.item_id=" + p(1) + "),updated_at=CURRENT_TIMESTAMP WHERE id=" + p(2) + " AND item_id IS NULL AND store_id IS NULL"
	res, err := tx.ExecContext(ctx, query, x.ID, r.Released.Int64)
	if err != nil {
		return err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return err
	}
	if n != 1 {
		return operationInvalid("Исходный код уже занят или удалён")
	}
	return nil
}
func (d *DB) ReverseOperation(ctx context.Context, actor, id int64, comment *string, selections []store.ReverseSelection) (map[string]any, error) {
	if len(selections) == 0 {
		return nil, operationInvalid("Не выбрано ни одной строки для возврата")
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return nil, err
	}
	condition, args := d.movementCondition(actor, store.MovementFilter{})
	original, err := scanMovement(tx.QueryRowContext(ctx, movementSelect+condition+" AND o.id="+d.numbered(2), append(args, id)...))
	if err != nil {
		return nil, err
	}
	if original["is_reversal"] == true {
		return nil, operationInvalid("Откат является возвратом — откатывать его нельзя")
	}
	direction := "replenish"
	if original["direction"] == "replenish" {
		direction = "writeoff"
	}
	var spendWeight, fillWeight stock.Decimal
	seen := map[int64]bool{}
	source := []reverseSource{}
	p := d.numbered
	for _, s := range selections {
		if seen[s.RowID] {
			return nil, operationInvalid("Строка операции указана дважды")
		}
		seen[s.RowID] = true
		r := reverseSource{ID: s.RowID, Selection: s}
		query := "SELECT item_id,owner_id,item_title,quantity,reversed_quantity,property_id,amount,reversed_amount,released_code_id,before,after,property_before,property_after FROM stock_operation_item WHERE id=" + p(1) + " AND operation_id=" + p(2)
		if d.dialect == store.Postgres {
			query += " FOR UPDATE"
		}
		var before, after sql.NullInt64
		var pb, pa sql.NullFloat64
		err = tx.QueryRowContext(ctx, query, s.RowID, id).Scan(&r.Item, &r.Owner, &r.Title, &r.Quantity, &r.ReversedQuantity, &r.Property, &r.Amount, &r.ReversedAmount, &r.Released, &before, &after, &pb, &pa)
		if errors.Is(err, sql.ErrNoRows) {
			return nil, operationInvalid("Строка №%d не относится к операции №%d", s.RowID, id)
		}
		if err != nil {
			return nil, err
		}
		if !r.Owner.Valid || r.Owner.Int64 != actor {
			return nil, operationInvalid("Строка «%s» вам не принадлежит", r.Title)
		}
		if !r.Item.Valid {
			return nil, operationInvalid("Предмет «%s» удалён", r.Title)
		}
		if r.Amount.Valid {
			amount := stock.Int(s.Quantity)
			if s.Amount != nil {
				amount = *s.Amount
			}
			total, e := stock.FromFloat(r.Amount.Float64)
			if e != nil {
				return nil, e
			}
			done, e := stock.FromFloat(r.ReversedAmount)
			if e != nil {
				return nil, e
			}
			if amount.Cmp(stock.Int(0)) <= 0 || amount.Cmp(total.Sub(done)) > 0 {
				return nil, operationInvalid("Строка «%s»: превышен остаток возврата", r.Title)
			}
			r.Selection.Amount = &amount
		} else if s.Quantity <= 0 || s.Quantity > r.Quantity-r.ReversedQuantity {
			return nil, operationInvalid("Строка «%s»: превышен остаток возврата", r.Title)
		}
		r.Writeoff = direction == "writeoff"
		weight := stock.Int(s.Quantity)
		if r.Amount.Valid {
			weight = *r.Selection.Amount
			if pb.Valid && pa.Valid && pb.Float64 != pa.Float64 {
				r.Writeoff = pa.Float64 > pb.Float64
			}
		} else if before.Valid && after.Valid && before.Int64 != after.Int64 {
			r.Writeoff = after.Int64 > before.Int64
		}
		if r.Writeoff {
			spendWeight = spendWeight.Add(weight)
		} else {
			fillWeight = fillWeight.Add(weight)
		}
		source = append(source, r)
	}
	if spendWeight.Cmp(fillWeight) > 0 {
		direction = "writeoff"
	} else {
		direction = "replenish"
	}
	journal := []store.MovementRow{}
	// Partial selections for the same item are calculated together, so a
	// representable combined return does not fail on an intermediate balance.
	processed := map[int64]bool{}
	for _, r := range source {
		if processed[r.ID] {
			continue
		}
		processed[r.ID] = true
		x, err := d.item(ctx, tx, actor, r.Item.Int64)
		if errors.Is(err, store.ErrNotFound) {
			return nil, operationInvalid("Предмет «%s» удалён", r.Title)
		}
		if err != nil {
			return nil, err
		}
		rights, err := d.itemRights(ctx, tx, actor, x)
		if err != nil {
			return nil, err
		}
		if !slices.Contains(rights, "edit") {
			return nil, store.ErrForbidden
		}
		c, err := d.loadPartialConfig(ctx, tx, x.ID)
		if err != nil {
			return nil, err
		}
		if r.Amount.Valid {
			if len(c.Settings) == 0 {
				return nil, operationInvalid("Расход частями больше не настроен")
			}
			group := []reverseSource{r}
			for _, other := range source {
				if !processed[other.ID] && other.Amount.Valid && other.Item.Int64 == x.ID {
					group = append(group, other)
					processed[other.ID] = true
				}
			}
			// Aggregate repeated property rows for the calculation; preserve
			// each source row in the journal and its independent return limit.
			amounts := map[int64]stock.Decimal{}
			for _, g := range group {
				if !g.Property.Valid {
					return nil, operationInvalid("Свойство удалено")
				}
				amount := *g.Selection.Amount
				if g.Writeoff {
					amount = stock.Int(0).Sub(amount)
				}
				amounts[g.Property.Int64] = amounts[g.Property.Int64].Add(amount)
			}
			parts := []store.OperationPart{}
			for property, amount := range amounts {
				parts = append(parts, store.OperationPart{PropertyID: property, Amount: amount})
			}
			slices.SortFunc(parts, func(a, b store.OperationPart) int {
				if a.PropertyID < b.PropertyID {
					return -1
				}
				if a.PropertyID > b.PropertyID {
					return 1
				}
				return 0
			})
			applied, err := d.applyPartialChanges(ctx, tx, x, c, parts, amounts)
			if err != nil {
				return nil, err
			}
			byProperty := map[int64]store.MovementRow{}
			for _, row := range applied {
				byProperty[*row.PropertyID] = row
			}
			progress := map[int64]stock.Decimal{}
			for _, g := range group {
				row := byProperty[g.Property.Int64]
				base, err := stock.FromFloat(*row.PropertyBefore)
				if err != nil {
					return nil, err
				}
				prior := progress[g.Property.Int64]
				signed := *g.Selection.Amount
				if g.Writeoff {
					signed = stock.Int(0).Sub(signed)
				}
				next := prior.Add(signed)
				progress[g.Property.Int64] = next
				b, a := base.Add(prior), base.Add(next)
				bf, err := b.Float64()
				if err != nil {
					return nil, err
				}
				af, err := a.Float64()
				if err != nil {
					return nil, err
				}
				amount, err := g.Selection.Amount.Float64()
				if err != nil {
					return nil, err
				}
				row.SourceRowID = &g.ID
				row.OwnerID = intPtr(g.Owner)
				row.ItemTitle = g.Title
				row.Quantity = 0
				row.Amount = &amount
				row.PropertyBefore = &bf
				row.PropertyAfter = &af
				journal = append(journal, row)
				done, err := stock.FromFloat(g.ReversedAmount)
				if err != nil {
					return nil, err
				}
				n, err := done.Add(*g.Selection.Amount).Float64()
				if err != nil {
					return nil, err
				}
				if _, err = tx.ExecContext(ctx, "UPDATE stock_operation_item SET reversed_amount="+p(1)+",updated_at=CURRENT_TIMESTAMP WHERE id="+p(2), n, g.ID); err != nil {
					return nil, err
				}
			}
			continue
		}
		if len(c.Settings) > 0 {
			return nil, operationInvalid("Режим учёта предмета изменён")
		}
		before := effectiveQuantity(x.Quantity)
		quantity := r.Selection.Quantity
		after := before
		if r.Writeoff {
			if quantity > before {
				return nil, operationInvalid("Недостаточно количества для возврата пополнения")
			}
			after -= quantity
		} else {
			if before > math.MaxInt64-quantity {
				return nil, operationInvalid("Превышено допустимое количество")
			}
			after += quantity
		}
		if x.ReleaseCode {
			if r.Writeoff {
				return nil, operationInvalid("Для обратного списания необходимо выбрать конкретные коды")
			}
			if err = d.restoreReleasedCode(ctx, tx, x, r); err != nil {
				return nil, err
			}
			var count int64
			if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM code WHERE item_id="+p(1), x.ID).Scan(&count); err != nil {
				return nil, err
			}
			if count != after {
				return nil, operationInvalid("Количество не совпадает с числом кодов")
			}
		} else if r.Released.Valid {
			// Mode changed: do not steal a code now bound to another entity.
			if err = d.restoreReleasedCode(ctx, tx, x, r); err != nil {
				return nil, err
			}
		}
		if err = d.updateQuantity(ctx, tx, x.ID, after); err != nil {
			return nil, err
		}
		journal = append(journal, store.MovementRow{ItemID: &x.ID, OwnerID: intPtr(r.Owner), ItemTitle: r.Title, Quantity: quantity, Before: &before, After: &after, SourceRowID: &r.ID})
		if _, err = tx.ExecContext(ctx, "UPDATE stock_operation_item SET reversed_quantity=reversed_quantity+"+p(1)+",released_code_id=NULL,updated_at=CURRENT_TIMESTAMP WHERE id="+p(2), quantity, r.ID); err != nil {
			return nil, err
		}
	}
	if comment == nil || *comment == "" {
		s := fmt.Sprintf("Возврат операции №%d", id)
		comment = &s
	}
	reversal, err := d.recordMovement(ctx, tx, actor, direction, comment, &id, journal)
	if err != nil {
		return nil, err
	}
	if _, err = tx.ExecContext(ctx, "UPDATE stock_operation SET reversed_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE id="+p(1), id); err != nil {
		return nil, err
	}
	out, err := d.operationView(ctx, tx, actor, reversal, true)
	if err != nil {
		return nil, err
	}
	return out, tx.Commit()
}
