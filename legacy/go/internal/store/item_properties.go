package store

import (
	"fmt"
	"math"
	"regexp"
	"strconv"
	"strings"
	"unicode/utf8"
)

// Raw values are retained even if the property type subsequently changes.
// A nil section in an item patch means unchanged; an empty section clears it.
type ItemPropertyInput struct {
	PropertyID int64
	Values     []ItemPropertyValueInput
}
type ItemPropertyValueInput struct {
	Value             *string
	DictionaryValueID *int64
}
type ItemPropertyDefinition struct {
	Type         string
	DictionaryID *int64
}
type ItemPropertyValue struct {
	PropertyID        int64
	Value             *string
	DictionaryValueID *int64
	Sort              int
}
type ItemPropertyValidation struct {
	Fields map[string][]string
	First  string
}

func (v *ItemPropertyValidation) Error() string { return v.First }
func (v *ItemPropertyValidation) add(key, message string) {
	if v.First == "" {
		v.First = message
	}
	v.Fields[key] = append(v.Fields[key], message)
}

var intPattern = regexp.MustCompile("^[+-]?[0-9]{1,18}$")
var floatPattern = regexp.MustCompile("^[+-]?[0-9]+([.][0-9]+)?$")

func numberText(s string) string {
	return strings.NewReplacer(" ", "", "\u00a0", "", ",", ".").Replace(s)
}
func parseItemInt(value string) (int64, bool) {
	n := numberText(value)
	if !intPattern.MatchString(n) {
		return 0, false
	}
	v, err := strconv.ParseInt(n, 10, 64)
	return v, err == nil
}
func parseItemFloat(value string) (float64, bool) {
	n := numberText(value)
	if !floatPattern.MatchString(n) {
		return 0, false
	}
	v, err := strconv.ParseFloat(n, 64)
	return v, err == nil && !math.IsInf(v, 0) && !math.IsNaN(v)
}
func parseItemBool(value string) (bool, bool) {
	switch strings.ToLower(strings.Trim(strings.ReplaceAll(value, "\u00a0", " "), " ")) {
	case "да", "yes", "true", "1", "on":
		return true, true
	case "нет", "no", "false", "0", "off":
		return false, true
	default:
		return false, false
	}
}

// TypedItemValue mirrors the PostgreSQL generated columns and resource
// formatting for ordinary finite values; SQLite does not need regex or
// implicit SQL numeric casts to read them. Invalid conversions return nil.
func TypedItemValue(kind string, raw *string) *string {
	if raw == nil || kind == "dictionary" {
		return nil
	}
	var value string
	switch kind {
	case "string":
		value = strings.Trim(strings.ReplaceAll(*raw, "\u00a0", " "), " ")
		if value == "" {
			return nil
		}
	case "int":
		n, ok := parseItemInt(*raw)
		if !ok {
			return nil
		}
		value = strconv.FormatInt(n, 10)
	case "float":
		n, ok := parseItemFloat(*raw)
		if !ok {
			return nil
		}
		value = strings.TrimRight(strings.TrimRight(strconv.FormatFloat(n, 'f', 10, 64), "0"), ".")
		if value == "" || value == "-" {
			value = "0"
		}
	case "bool":
		n, ok := parseItemBool(*raw)
		if !ok {
			return nil
		}
		value = "нет"
		if n {
			value = "да"
		}
	default:
		return nil
	}
	return &value
}
func canonicalItemValue(kind, raw string) (string, error) {
	v := strings.Trim(strings.ReplaceAll(raw, "\u00a0", " "), " \t\r\n\x00\v")
	if v == "" {
		return "", fmt.Errorf("Пустое значение")
	}
	switch kind {
	case "string":
		return v, nil
	case "int":
		n, ok := parseItemInt(v)
		if !ok {
			return "", fmt.Errorf("«%s» не целое число в допустимом диапазоне (до 18 цифр)", v)
		}
		return strconv.FormatInt(n, 10), nil
	case "float":
		n, ok := parseItemFloat(v)
		if !ok {
			return "", fmt.Errorf("«%s» не число", v)
		}
		if n == 0 {
			n = 0
		}
		return strconv.FormatFloat(n, 'g', -1, 64), nil
	case "bool":
		n, ok := parseItemBool(v)
		if !ok {
			return "", fmt.Errorf("«%s» не да/нет", v)
		}
		if n {
			return "да", nil
		}
		return "нет", nil
	default:
		return "", fmt.Errorf("Свойство из справочника заполняется выбором значения")
	}
}

// NormalizeItemProperties validates the entire section before any writes,
// deduplicates equivalent values across repeated property rows, and maintains
// independent sort counters. Definitions must be scoped by the caller.
func NormalizeItemProperties(rows []ItemPropertyInput, definitions map[int64]ItemPropertyDefinition, dictionaryOwners map[int64]int64) ([]ItemPropertyValue, error) {
	out := []ItemPropertyValue{}
	validation := &ItemPropertyValidation{Fields: map[string][]string{}}
	sorts := map[int64]int{}
	seen := map[int64]map[string]bool{}
	for i, row := range rows {
		key := fmt.Sprintf("properties.%d", i)
		def, ok := definitions[row.PropertyID]
		if !ok {
			validation.add(key, "Свойство не найдено")
			continue
		}
		if seen[row.PropertyID] == nil {
			seen[row.PropertyID] = map[string]bool{}
		}
		for j, raw := range row.Values {
			k := fmt.Sprintf("%s.values.%d", key, j)
			x := ItemPropertyValue{PropertyID: row.PropertyID}
			var fingerprint string
			if def.Type == "dictionary" {
				if raw.DictionaryValueID == nil {
					continue
				}
				owner, ok := dictionaryOwners[*raw.DictionaryValueID]
				if !ok {
					validation.add(k+".dictionary_value_id", "Значение не найдено в справочнике")
					continue
				}
				if def.DictionaryID == nil || owner != *def.DictionaryID {
					validation.add(k+".dictionary_value_id", "Значение принадлежит другому справочнику")
					continue
				}
				id := *raw.DictionaryValueID
				x.DictionaryValueID = &id
				fingerprint = "d" + strconv.FormatInt(id, 10)
			} else {
				if raw.Value == nil || strings.TrimSpace(*raw.Value) == "" {
					continue
				}
				if utf8.RuneCountInString(*raw.Value) > 1000 {
					validation.add(k+".value", "The value field must not be greater than 1000 characters.")
					continue
				}
				value, err := canonicalItemValue(def.Type, *raw.Value)
				if err != nil {
					validation.add(k+".value", err.Error())
					continue
				}
				// Preserve input, not its canonical representation.
				v := *raw.Value
				x.Value = &v
				fingerprint = "v" + value
			}
			if seen[row.PropertyID][fingerprint] {
				continue
			}
			seen[row.PropertyID][fingerprint] = true
			x.Sort = sorts[row.PropertyID]
			sorts[row.PropertyID]++
			out = append(out, x)
		}
	}
	if len(validation.Fields) > 0 {
		return nil, validation
	}
	return out, nil
}
