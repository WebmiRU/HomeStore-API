package store

import (
	"errors"
	"testing"
)

func valueString(s string) *string { return &s }
func valueID(i int64) *int64       { return &i }
func TestItemPropertyNormalization(t *testing.T) {
	defs := map[int64]ItemPropertyDefinition{1: {Type: "int"}, 2: {Type: "float"}, 3: {Type: "bool"}, 4: {Type: "dictionary", DictionaryID: valueID(8)}, 5: {Type: "string"}}
	in := []ItemPropertyInput{
		{PropertyID: 1, Values: []ItemPropertyValueInput{{Value: valueString("007")}, {Value: valueString("+7")}, {Value: valueString("1\u00a0000")}}},
		{PropertyID: 2, Values: []ItemPropertyValueInput{{Value: valueString("1,50")}, {Value: valueString("1.5")}}},
		{PropertyID: 3, Values: []ItemPropertyValueInput{{Value: valueString("ДА")}, {Value: valueString("yes")}, {Value: valueString("нет")}}},
		{PropertyID: 1, Values: []ItemPropertyValueInput{{Value: valueString("9")}}},
		{PropertyID: 4, Values: []ItemPropertyValueInput{{DictionaryValueID: valueID(11)}, {DictionaryValueID: valueID(11)}, {}}},
		{PropertyID: 5, Values: []ItemPropertyValueInput{{Value: valueString("  текст  ")}, {Value: valueString("текст")}}},
	}
	out, err := NormalizeItemProperties(in, defs, map[int64]int64{11: 8})
	if err != nil || len(out) != 8 {
		t.Fatal(out, err)
	}
	if *out[0].Value != "007" || out[1].Sort != 1 || *out[2].Value != "1,50" || out[5].Sort != 2 || out[6].DictionaryValueID == nil || out[6].Value != nil || *out[7].Value != "  текст  " {
		t.Fatal(out)
	}
	bad := []ItemPropertyInput{{PropertyID: 1, Values: []ItemPropertyValueInput{{Value: valueString("1.5")}}}, {PropertyID: 4, Values: []ItemPropertyValueInput{{DictionaryValueID: valueID(12)}}}, {PropertyID: 999}}
	result, err := NormalizeItemProperties(bad, defs, map[int64]int64{12: 9})
	var invalid *ItemPropertyValidation
	if result != nil || !errors.As(err, &invalid) || len(invalid.Fields) != 3 {
		t.Fatal(result, err)
	}
}
func TestTypedItemValue(t *testing.T) {
	for _, c := range []struct{ kind, raw, want string }{
		{"int", "007", "7"}, {"int", "-1\u00a0000", "-1000"}, {"float", "1,50", "1.5"}, {"float", "0.123456789012", "0.123456789"}, {"bool", "ДА", "да"}, {"bool", "off", "нет"}, {"string", "  007  ", "007"},
	} {
		got := TypedItemValue(c.kind, &c.raw)
		if got == nil || *got != c.want {
			t.Fatal(c, got)
		}
	}
	for _, c := range []struct{ kind, raw string }{{"int", "1.5"}, {"int", "9999999999999999999"}, {"float", "NaN"}, {"float", "1e3"}, {"bool", "unknown"}, {"dictionary", "abc"}, {"string", "  "}} {
		if v := TypedItemValue(c.kind, &c.raw); v != nil {
			t.Fatal(c, *v)
		}
	}
}
