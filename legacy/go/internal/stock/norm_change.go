package stock

import (
	"errors"
	"sort"
)

type NormSetting struct {
	PropertyID int64
	Norm       Decimal
	FullReason bool
}
type NormChange struct {
	OldQuantity    int64
	Old            []PartialSetting
	New            []NormSetting
	Decisions      map[int64]string
	ActualQuantity *int64
	ActualTotals   map[int64]Decimal
}
type NormResult struct {
	Quantity  int64
	Remaining map[int64]Decimal
	Totals    map[int64]Decimal
}
type NormDecisionRequired struct{ IDs []int64 }

func (e *NormDecisionRequired) Error() string { return "norm change requires a decision" }

// PlanNormChange does not modify input. A new setting starts full; retained
// settings preserve the actual stock unless keep/custom explicitly changes it.
// A common piece count must fit all retained properties, not just the first.
func PlanNormChange(c NormChange) (NormResult, error) {
	out := NormResult{Quantity: c.OldQuantity, Remaining: map[int64]Decimal{}, Totals: map[int64]Decimal{}}
	if c.OldQuantity < 0 {
		return out, ErrUnrepresentable
	}
	old := map[int64]PartialSetting{}
	for _, x := range c.Old {
		if x.Norm.Cmp(Int(0)) <= 0 {
			return out, ErrInvalidNorm
		}
		if _, ok := old[x.PropertyID]; ok {
			return out, errors.New("duplicate old setting")
		}
		old[x.PropertyID] = x
	}
	needed := []int64{}
	seen := map[int64]bool{}
	recalculate, keep, custom := false, false, false
	for _, x := range c.New {
		if x.Norm.Cmp(Int(0)) <= 0 || seen[x.PropertyID] {
			return out, ErrInvalidNorm
		}
		seen[x.PropertyID] = true
		prev, ok := old[x.PropertyID]
		if !ok {
			continue
		}
		mode := c.Decisions[x.PropertyID]
		if mode == "custom" {
			custom = true
		}
		if prev.Norm.Cmp(x.Norm) == 0 || c.OldQuantity == 0 {
			continue
		}
		switch mode {
		case "recalculate":
			recalculate = true
		case "keep":
			keep = true
		case "custom":
			custom = true
		default:
			needed = append(needed, x.PropertyID)
		}
	}
	if len(needed) > 0 {
		sort.Slice(needed, func(i, j int) bool { return needed[i] < needed[j] })
		return out, &NormDecisionRequired{IDs: needed}
	}
	if custom {
		if c.ActualQuantity == nil || *c.ActualQuantity < 0 || len(c.ActualTotals) == 0 {
			return out, ErrUnrepresentable
		}
		out.Quantity = *c.ActualQuantity
		for id := range c.ActualTotals {
			if !seen[id] {
				return out, ErrUnrepresentable
			}
		}
	} else if recalculate {
		var q int64
		reasons := 0
		for _, x := range c.New {
			prev, ok := old[x.PropertyID]
			if !ok || !x.FullReason {
				continue
			}
			rem := prev.Norm
			if prev.Remaining != nil {
				rem = *prev.Remaining
			}
			total := Total(c.OldQuantity, prev.Norm, rem)
			if c.Decisions[x.PropertyID] == "keep" {
				total = Total(c.OldQuantity, x.Norm, minDecimal(rem, x.Norm))
			}
			n, err := PiecesInStock(total, x.Norm)
			if err != nil {
				return out, err
			}
			q = max(q, n)
			reasons++
		}
		if reasons > 0 {
			out.Quantity = q
		}
		if keep && out.Quantity != c.OldQuantity {
			return out, ErrUnrepresentable
		}
	}
	var held int64
	reasons := 0
	for _, x := range c.New {
		prev, ok := old[x.PropertyID]
		total := x.Norm.MulInt(out.Quantity)
		if ok {
			rem := prev.Norm
			if prev.Remaining != nil {
				rem = *prev.Remaining
			}
			if rem.Cmp(Int(0)) < 0 || rem.Cmp(prev.Norm) > 0 {
				return out, ErrUnrepresentable
			}
			total = Total(c.OldQuantity, prev.Norm, rem)
			if c.Decisions[x.PropertyID] == "keep" {
				total = Total(c.OldQuantity, x.Norm, minDecimal(rem, x.Norm))
			}
		}
		if actual, ok := c.ActualTotals[x.PropertyID]; custom && ok {
			total = actual
		} else if custom && c.Decisions[x.PropertyID] == "custom" {
			return out, ErrUnrepresentable
		}
		if total.Cmp(Int(0)) < 0 {
			return out, ErrUnrepresentable
		}
		remaining := Decimal{}
		if out.Quantity == 0 {
			if total.Cmp(Int(0)) != 0 {
				return out, ErrUnrepresentable
			}
		} else {
			remaining = total.Sub(x.Norm.MulInt(out.Quantity - 1))
			if remaining.Cmp(Int(0)) < 0 || remaining.Cmp(x.Norm) > 0 {
				return out, ErrUnrepresentable
			}
		}
		out.Remaining[x.PropertyID] = remaining
		out.Totals[x.PropertyID] = total
		if x.FullReason {
			n, err := PiecesInStock(total, x.Norm)
			if err != nil {
				return out, err
			}
			held = max(held, n)
			reasons++
		}
	}
	if custom && reasons > 0 && held != out.Quantity {
		return out, ErrUnrepresentable
	}
	return out, nil
}
