package stock

import "testing"

func TestCombinedPartialMovement(t *testing.T) {
	s := []PartialSetting{{PropertyID: 1, Norm: dec("1000"), FullReason: true}, {PropertyID: 2, Norm: dec("500"), FullReason: true}}
	r, err := ApplyPartialBatch(2, s, map[int64]Decimal{1: dec("1500"), 2: dec("750")}, true)
	if err != nil || r.Quantity != 1 || r.Remaining[1].String() != "500" || r.Remaining[2].String() != "250" {
		t.Fatal(r, err)
	}
}
