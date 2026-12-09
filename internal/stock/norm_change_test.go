package stock

import (
	"errors"
	"testing"
)

func TestPlanNormChange(t *testing.T) {
	c := NormChange{OldQuantity: 2, Old: []PartialSetting{{PropertyID: 1, Norm: dec("1000"), Remaining: ptr(dec("900")), FullReason: true}}, New: []NormSetting{{PropertyID: 1, Norm: dec("500"), FullReason: true}}}
	_, err := PlanNormChange(c)
	var need *NormDecisionRequired
	if !errors.As(err, &need) || len(need.IDs) != 1 {
		t.Fatal(err)
	}
	c.Decisions = map[int64]string{1: "recalculate"}
	r, err := PlanNormChange(c)
	if err != nil || r.Quantity != 4 || r.Totals[1].String() != "1900" || r.Remaining[1].String() != "400" {
		t.Fatal(r, err)
	}
	c.Decisions[1] = "keep"
	r, err = PlanNormChange(c)
	if err != nil || r.Quantity != 2 || r.Totals[1].String() != "1000" {
		t.Fatal(r, err)
	}
	c.Decisions[1] = "custom"
	q := int64(3)
	c.ActualQuantity = &q
	c.ActualTotals = map[int64]Decimal{1: dec("1200")}
	r, err = PlanNormChange(c)
	if err != nil || r.Quantity != 3 || r.Remaining[1].String() != "200" {
		t.Fatal(r, err)
	}
	c.ActualTotals[1] = dec("900")
	if _, err = PlanNormChange(c); !errors.Is(err, ErrUnrepresentable) {
		t.Fatal(err)
	}
}
func TestNormChangeDoesNotLoseOtherProperty(t *testing.T) {
	c := NormChange{OldQuantity: 2, Old: []PartialSetting{{PropertyID: 1, Norm: dec("1000"), FullReason: true}, {PropertyID: 2, Norm: dec("500"), FullReason: true}}, New: []NormSetting{{PropertyID: 1, Norm: dec("500"), FullReason: true}, {PropertyID: 2, Norm: dec("500"), FullReason: true}}, Decisions: map[int64]string{1: "recalculate"}}
	if _, err := PlanNormChange(c); !errors.Is(err, ErrUnrepresentable) {
		t.Fatal(err)
	}
}
