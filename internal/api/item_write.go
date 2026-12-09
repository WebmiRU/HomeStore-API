package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"math"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func itemWriteHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.ItemWriteRepository)
		if !ok {
			internalError(w, errors.New("item write repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		fail := func(err error) {
			var ref *store.ReferenceError
			var invalid *store.ItemPropertyValidation
			var prompt *store.NormPrompt
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Item] " + r.PathValue("model")})
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.As(err, &prompt):
				jsonResponse(w, 422, map[string]any{"message": prompt.Error(), "errors": map[string]any{"partial_norms": []string{prompt.Error()}, "partial_norms_rows": prompt.Rows}})
			case errors.Is(err, store.ErrPartialQuantity):
				dictionaryValidation(w, "quantity", "У предмета, который расходуется частями, количество считается по остатку свойств")
			case errors.Is(err, store.ErrInvalidQuantity):
				dictionaryValidation(w, "quantity", "The quantity must not be negative.")
			case errors.Is(err, store.ErrPartialSettings):
				dictionaryValidation(w, "partial_properties", "Некорректные настройки частичного списания")
			case errors.Is(err, store.ErrCodeStoreConflict):
				dictionaryValidation(w, "codes", "Код уже привязан к хранилищу")
			case errors.As(err, &ref):
				dictionaryValidation(w, ref.Field, "The selected "+strings.ReplaceAll(ref.Field, "_", " ")+" is invalid.")
			case errors.As(err, &invalid):
				jsonResponse(w, 422, map[string]any{"message": invalid.First, "errors": invalid.Fields})
			default:
				internalError(w, err)
			}
		}
		if r.Method == "DELETE" {
			id, ok := inputID(r, "model")
			if !ok || id == 0 {
				fail(store.ErrNotFound)
				return
			}
			if err := s.DeleteItem(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		if r.Method == "PUT" {
			id, ok := inputID(r, "model")
			if !ok || id == 0 {
				fail(store.ErrNotFound)
				return
			}
			patch, ok := parseItemUpdate(w, body)
			if !ok {
				return
			}
			x, err := s.UpdateItem(r.Context(), actor, id, patch, clientIP(r), r.UserAgent())
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": itemResource(x, english(r))})
			return
		}
		input, ok := parseItemCreate(w, body)
		if !ok {
			return
		}
		x, err := s.CreateItem(r.Context(), actor, input, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		jsonResponse(w, 201, map[string]any{"data": itemResource(x, english(r))})
	}
}
func boolInput(raw any) (bool, bool) {
	switch x := raw.(type) {
	case bool:
		return x, true
	case json.Number:
		return x == "1", x == "0" || x == "1"
	case string:
		return x == "1", x == "0" || x == "1"
	}
	return false, false
}
func signedIntInput(raw any) (int64, bool) {
	switch x := raw.(type) {
	case json.Number:
		n, e := x.Int64()
		return n, e == nil
	case string:
		n, e := strconv.ParseInt(x, 10, 64)
		return n, e == nil
	}
	return 0, false
}
func floatInput(raw any) (float64, bool) {
	var n float64
	var err error
	switch x := raw.(type) {
	case json.Number:
		n, err = x.Float64()
	case string:
		n, err = strconv.ParseFloat(x, 64)
	default:
		return 0, false
	}
	return n, err == nil && !math.IsNaN(n) && !math.IsInf(n, 0)
}
func parseItemCreate(w http.ResponseWriter, b map[string]any) (store.ItemCreate, bool) {
	var x store.ItemCreate
	fail := func(key, msg string) (store.ItemCreate, bool) { dictionaryValidation(w, key, msg); return x, false }
	title, ok := b["title"].(string)
	title = strings.TrimSpace(title)
	if !ok || title == "" {
		return fail("title", "The title field is required.")
	}
	if utf8.RuneCountInString(title) > 500 {
		return fail("title", "The title field must not be greater than 500 characters.")
	}
	x.Title = title
	if raw := b["title_print"]; raw != nil {
		v, ok := raw.(string)
		if !ok || utf8.RuneCountInString(v) > 500 {
			return fail("title_print", "Invalid print title.")
		}
		v = strings.TrimSpace(v)
		if v != "" {
			x.TitlePrint = &v
		}
	}
	for _, f := range []struct {
		key  string
		dest **int64
	}{{"category_id", &x.CategoryID}, {"vendor_id", &x.VendorID}, {"store_id", &x.StoreID}, {"quantity", &x.Quantity}} {
		raw := b[f.key]
		if raw == nil || raw == "" {
			continue
		}
		n, ok := signedIntInput(raw)
		if !ok || f.key != "quantity" && n <= 0 {
			return fail(f.key, "The "+strings.ReplaceAll(f.key, "_", " ")+" field must be an integer.")
		}
		*f.dest = &n
	}
	if raw, exists := b["release_code_on_writeoff"]; exists {
		v, ok := boolInput(raw)
		if !ok {
			return fail("release_code_on_writeoff", "The release code on writeoff field must be true or false.")
		}
		x.ReleaseCode = v
	}
	var codes []any
	if raw, exists := b["codes"]; exists {
		if raw != nil {
			var ok bool
			codes, ok = raw.([]any)
			if !ok || len(codes) > 100 {
				return fail("codes", "The codes field must be an array of at most 100 items.")
			}
		}
	} else if raw, exists := b["code"]; exists {
		codes = []any{raw}
	}
	for i, raw := range codes {
		if raw == nil {
			continue
		}
		v, ok := raw.(string)
		if !ok {
			return fail(fmt.Sprintf("codes.%d", i), "The code must be a string.")
		}
		v = strings.TrimSpace(v)
		if v == "" {
			continue
		}
		n := utf8.RuneCountInString(v)
		if n < 8 || n > 256 {
			return fail(fmt.Sprintf("codes.%d", i), "The code must contain between 8 and 256 characters.")
		}
		x.Codes = append(x.Codes, v)
	}
	if raw := b["properties"]; raw != nil {
		list, ok := raw.([]any)
		if !ok || len(list) > 1000 {
			return fail("properties", "Invalid properties array.")
		}
		for i, raw := range list {
			key := fmt.Sprintf("properties.%d", i)
			m, ok := raw.(map[string]any)
			if !ok {
				return fail(key, "Invalid property.")
			}
			id, ok := intInput(m["property_id"])
			if !ok {
				return fail(key+".property_id", "Invalid property id.")
			}
			p := store.ItemPropertyInput{PropertyID: id}
			if raw, exists := m["values"]; exists {
				values, ok := raw.([]any)
				if !ok || len(values) > 1000 {
					return fail(key+".values", "Invalid values array.")
				}
				for j, raw := range values {
					if raw == nil {
						continue
					}
					key := fmt.Sprintf("%s.values.%d", key, j)
					m, ok := raw.(map[string]any)
					if !ok {
						return fail(key, "Invalid property value.")
					}
					var v store.ItemPropertyValueInput
					if raw := m["value"]; raw != nil {
						s, ok := raw.(string)
						if !ok || utf8.RuneCountInString(s) > 1000 {
							return fail(key+".value", "Invalid value.")
						}
						v.Value = &s
					}
					if raw := m["dictionary_value_id"]; raw != nil {
						id, ok := intInput(raw)
						if !ok {
							return fail(key+".dictionary_value_id", "Invalid dictionary value id.")
						}
						v.DictionaryValueID = &id
					}
					p.Values = append(p.Values, v)
				}
			}
			x.Properties = append(x.Properties, p)
		}
	}
	if raw := b["partial_properties"]; raw != nil {
		list, ok := raw.([]any)
		if !ok || len(list) > 50 {
			return fail("partial_properties", "Invalid partial properties array.")
		}
		for i, raw := range list {
			key := fmt.Sprintf("partial_properties.%d", i)
			m, ok := raw.(map[string]any)
			if !ok {
				return fail(key, "Invalid partial property.")
			}
			id, ok := intInput(m["property_id"])
			if !ok {
				return fail(key+".property_id", "Invalid property id.")
			}
			p := store.ItemPartialInput{PropertyID: id, Step: 1, FullReason: true, Sort: int64(i)}
			if raw, exists := m["step"]; exists {
				n, ok := floatInput(raw)
				if !ok || n <= 0 {
					return fail(key+".step", "Шаг списания должен быть больше нуля")
				}
				p.Step = n
			}
			if raw, exists := m["is_full_reason"]; exists {
				v, ok := boolInput(raw)
				if !ok {
					return fail(key+".is_full_reason", "Invalid boolean.")
				}
				p.FullReason = v
			}
			if raw, exists := m["sort"]; exists {
				v, ok := signedIntInput(raw)
				if !ok {
					return fail(key+".sort", "Invalid sort.")
				}
				p.Sort = v
			}
			x.Partial = append(x.Partial, p)
		}
	}
	if raw := b["images"]; raw != nil {
		list, ok := raw.([]any)
		if !ok || len(list) > 50 {
			return fail("images", "Invalid images array.")
		}
		for i, raw := range list {
			key := fmt.Sprintf("images.%d", i)
			m, ok := raw.(map[string]any)
			if !ok {
				return fail(key, "Invalid image.")
			}
			id, ok := intInput(m["id"])
			if !ok {
				return fail(key+".id", "Invalid image id.")
			}
			a := store.ImageAttach{ID: id}
			if raw := m["alt"]; raw != nil {
				v, ok := raw.(string)
				if !ok || utf8.RuneCountInString(v) > 255 {
					return fail(key+".alt", "Invalid image description.")
				}
				v = strings.TrimSpace(v)
				if v != "" {
					a.Alt = &v
				}
			}
			x.Images = append(x.Images, a)
		}
	}
	return x, true
}

func parseItemUpdate(w http.ResponseWriter, b map[string]any) (store.ItemUpdate, bool) {
	x := store.ItemUpdate{Present: map[string]bool{}, Decisions: map[int64]string{}, ActualTotals: map[int64]stock.Decimal{}}
	fail := func(key, msg string) (store.ItemUpdate, bool) { dictionaryValidation(w, key, msg); return x, false }
	copyBody := map[string]any{}
	for k, v := range b {
		copyBody[k] = v
		x.Present[k] = true
	}
	if !x.Present["title"] {
		copyBody["title"] = "_"
	}
	v, ok := parseItemCreate(w, copyBody)
	if !ok {
		return x, false
	}
	x.Values = v
	if raw, exists := b["partial_norms"]; exists {
		m, ok := raw.(map[string]any)
		if !ok {
			return fail("partial_norms", "Invalid norm decisions.")
		}
		for k, raw := range m {
			id, ok := intInput(k)
			mode, valid := raw.(string)
			if !ok || !valid || mode != "keep" && mode != "recalculate" && mode != "custom" {
				return fail("partial_norms."+k, "Invalid norm decision.")
			}
			x.Decisions[id] = mode
		}
	}
	if raw, exists := b["partial_actual"]; exists {
		m, ok := raw.(map[string]any)
		if !ok {
			return fail("partial_actual", "Invalid actual balance.")
		}
		if raw, exists := m["quantity"]; exists {
			q, ok := signedIntInput(raw)
			if !ok || q < 0 {
				return fail("partial_actual.quantity", "Invalid actual quantity.")
			}
			x.ActualQuantity = &q
		}
		if raw, exists := m["properties"]; exists {
			props, ok := raw.(map[string]any)
			if !ok {
				return fail("partial_actual.properties", "Invalid actual totals.")
			}
			for k, raw := range props {
				id, ok := intInput(k)
				if !ok {
					return fail("partial_actual.properties."+k, "Invalid property id.")
				}
				var text string
				switch v := raw.(type) {
				case string:
					text = v
				case json.Number:
					text = v.String()
				default:
					return fail("partial_actual.properties."+k, "Invalid total.")
				}
				n, err := stock.ParseDecimal(text)
				if err != nil || n.Cmp(stock.Int(0)) < 0 {
					return fail("partial_actual.properties."+k, "Invalid total.")
				}
				x.ActualTotals[id] = n
			}
		}
	}
	return x, true
}
