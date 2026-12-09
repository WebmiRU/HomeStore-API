package stock

import (
	"encoding/json"
	"errors"
	"testing"
)

func dec(s string) Decimal {
	d, err := ParseDecimal(s)
	if err != nil {
		panic(err)
	}
	return d
}
func ptr(d Decimal) *Decimal { return &d }
func TestPartialSingleProperty(t *testing.T) {
	s := []PartialSetting{{PropertyID: 1, Norm: dec("1000"), FullReason: true}}
	a, err := ApplyPartial(2, s, 1, dec("1100"), true)
	if err != nil || a.Quantity != 1 || a.Remaining[1].String() != "900" {
		t.Fatal(a, err)
	}
	s[0].Remaining = ptr(a.Remaining[1])
	b, err := ApplyPartial(a.Quantity, s, 1, dec("900"), true)
	if err != nil || !b.Emptied || b.Quantity != 0 || b.Remaining[1].String() != "0" {
		t.Fatal(b, err)
	}
	s[0].Remaining = ptr(b.Remaining[1])
	c, err := ApplyPartial(0, s, 1, dec("1100"), false)
	if err != nil || c.Quantity != 2 || c.Remaining[1].String() != "100" {
		t.Fatal(c, err)
	}
}
func TestDecimalNoDrift(t *testing.T) {
	s := []PartialSetting{{PropertyID: 1, Norm: dec("1,0"), FullReason: true}}
	q := int64(1)
	for i := 0; i < 10; i++ {
		r, err := ApplyPartial(q, s, 1, dec("0.1"), true)
		if err != nil {
			t.Fatal(i, err)
		}
		q = r.Quantity
		s[0].Remaining = ptr(r.Remaining[1])
	}
	if q != 0 || s[0].Remaining.String() != "0" {
		t.Fatal(q, s)
	}
	n, err := PiecesInStock(dec("40001"), dec("10000"))
	if err != nil || n != 5 {
		t.Fatal(n, err)
	}
	n, err = PiecesInStock(dec("0.3"), dec("0.1"))
	if err != nil || n != 3 {
		t.Fatal(n, err)
	}
	b, err := json.Marshal(dec("0.000000000001"))
	if err != nil || string(b) != "0.000000000001" {
		t.Fatal(string(b), err)
	}
}
func TestPartialMultipleProperties(t *testing.T) {
	s := []PartialSetting{{PropertyID: 1, Norm: dec("1000"), FullReason: true}, {PropertyID: 2, Norm: dec("500"), FullReason: true}}
	r, err := ApplyPartial(1, s, 1, dec("1000"), true)
	if err != nil || r.Quantity != 1 || r.Remaining[1].String() != "0" || r.Remaining[2].String() != "500" {
		t.Fatal(r, err)
	}
	for i := range s {
		s[i].Remaining = ptr(r.Remaining[s[i].PropertyID])
	}
	r, err = ApplyPartial(1, s, 2, dec("500"), true)
	if err != nil || r.Quantity != 0 {
		t.Fatal(r, err)
	}
	s[0].Remaining = nil
	s[1].Remaining = nil
	if _, err = ApplyPartial(2, s, 1, dec("1500"), true); !errors.Is(err, ErrUnrepresentable) {
		t.Fatal(err)
	}
	if _, err = ApplyPartial(2, s, 1, dec("2001"), true); !errors.Is(err, ErrInsufficient) {
		t.Fatal(err)
	}
	if _, err = ApplyPartial(2, s, 1, dec("0"), true); !errors.Is(err, ErrInvalidAmount) {
		t.Fatal(err)
	}
}
func TestNormChange(t *testing.T) {
	r, err := ChangeNorm(2, dec("1000"), dec("900"), dec("500"), "recalculate")
	if err != nil || r.Quantity != 4 || r.Remaining[0].String() != "400" {
		t.Fatal(r, err)
	}
	r, err = ChangeNorm(2, dec("1000"), dec("900"), dec("500"), "keep")
	if err != nil || r.Quantity != 2 || r.Remaining[0].String() != "500" {
		t.Fatal(r, err)
	}
}
