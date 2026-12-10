package sqlstore

import (
	"context"
	"database/sql"
	"slices"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func (d *DB) CorrectStock(ctx context.Context, actor int64, comment *string, input []store.CorrectionInput, ip, agent string) (map[string]any, error) {
	if len(input) == 0 {
		return nil, operationInvalid("Не указаны предметы")
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return nil, err
	}
	defer tx.Rollback()
	if err = d.lockStoreTree(ctx, tx); err != nil {
		return nil, err
	}
	journal := []store.MovementRow{}
	codes := []string{}
	seen := map[int64]bool{}
	spend, fill := stock.Int(0), stock.Int(0)
	for _, in := range input {
		if seen[in.ItemID] {
			return nil, operationInvalid("Предмет указан дважды")
		}
		seen[in.ItemID] = true
		x, err := d.item(ctx, tx, actor, in.ItemID)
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
		var rows []store.MovementRow
		if len(c.Settings) > 0 {
			byID := map[int64]stock.PartialSetting{}
			for _, p := range c.Settings {
				byID[p.PropertyID] = p
			}
			amounts := map[int64]stock.Decimal{}
			parts := []store.OperationPart{}
			properties := map[int64]bool{}
			for _, p := range in.Properties {
				if properties[p.PropertyID] {
					return nil, operationInvalid("Свойство указано дважды")
				}
				properties[p.PropertyID] = true
				s, ok := byID[p.PropertyID]
				if !ok {
					return nil, operationInvalid("Свойство не расходуется частями")
				}
				if p.Amount.Cmp(stock.Int(0)) < 0 {
					return nil, operationInvalid("Остаток не может быть отрицательным")
				}
				rem := s.Norm
				if s.Remaining != nil {
					rem = *s.Remaining
				}
				delta := p.Amount.Sub(stock.Total(effectiveQuantity(x.Quantity), s.Norm, rem))
				if delta.Cmp(stock.Int(0)) == 0 {
					continue
				}
				amounts[p.PropertyID] = delta
				parts = append(parts, p)
				if delta.Cmp(stock.Int(0)) < 0 {
					spend = spend.Sub(delta)
				} else {
					fill = fill.Add(delta)
				}
			}
			if len(parts) > 0 {
				rows, err = d.applyPartialChanges(ctx, tx, x, c, parts, amounts)
				if err != nil {
					return nil, err
				}
			}
		} else {
			if len(in.Properties) > 0 {
				return nil, operationInvalid("Предмет не расходуется частями")
			}
			if in.Quantity == nil {
				continue
			}
			if x.ReleaseCode {
				return nil, store.ErrCodedReplenishment
			}
			before, after := effectiveQuantity(x.Quantity), *in.Quantity
			if after < 0 {
				return nil, store.ErrInvalidQuantity
			}
			if before == after {
				continue
			}
			delta := after - before
			writeoff := delta < 0
			if writeoff {
				delta = -delta
				spend = spend.Add(stock.Int(delta))
			} else {
				fill = fill.Add(stock.Int(delta))
			}
			row, err := d.applyOrdinaryDelta(ctx, tx, x, delta, writeoff, nil)
			if err != nil {
				return nil, err
			}
			rows = []store.MovementRow{row}
		}
		if len(rows) == 0 {
			continue
		}
		var code sql.NullString
		err = tx.QueryRowContext(ctx, "SELECT code FROM code WHERE item_id="+d.Placeholder(1)+" ORDER BY id LIMIT 1", x.ID).Scan(&code)
		if err != nil && err != sql.ErrNoRows {
			return nil, err
		}
		for _, row := range rows {
			journal = append(journal, row)
			codes = append(codes, code.String)
		}
	}
	if len(journal) == 0 {
		return nil, operationInvalid("Фактический остаток совпадает с тем, что уже заведено")
	}
	direction := "replenish"
	if spend.Cmp(fill) > 0 {
		direction = "writeoff"
	}
	label := "Корректировка"
	if comment != nil && strings.TrimSpace(*comment) != "" {
		label += ": " + strings.TrimSpace(*comment)
	}
	id, err := d.recordMovement(ctx, tx, actor, direction, &label, nil, journal)
	if err != nil {
		return nil, err
	}
	if err = d.operationAudit(ctx, tx, actor, id, direction, &label, ip, agent, journal, codes); err != nil {
		return nil, err
	}
	out, err := d.operationView(ctx, tx, actor, id, true)
	if err != nil {
		return nil, err
	}
	return out, tx.Commit()
}
