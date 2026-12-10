package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"
)

func propertyResource(x store.Property, en bool) map[string]any {
	labels := map[string]string{"string": "Текст", "int": "Целое число", "float": "Дробное число", "bool": "Да/Нет", "dictionary": "Из справочника"}
	if en {
		labels = map[string]string{"string": "Text", "int": "Whole number", "float": "Fractional number", "bool": "Yes/No", "dictionary": "From a dictionary"}
	}
	m := map[string]any{"id": x.ID, "user_id": x.UserID, "title": x.Title, "type": x.Type, "type_label": labels[x.Type], "group_id": x.GroupID, "group": x.Group, "unit_id": x.UnitID, "unit": x.Unit, "dictionary_id": x.DictionaryID, "dictionary": x.Dictionary, "created_at": x.CreatedAt, "updated_at": x.UpdatedAt}
	if x.User != nil {
		m["user"] = x.User
	}
	if x.ValuesCount != nil {
		m["values_count"] = *x.ValuesCount
	}
	return m
}
func propertyHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.PropertyRepository)
		if !ok {
			internalError(w, errors.New("property repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		var id int64
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Property] " + r.PathValue("model")})
		}
		fail := func(err error) {
			var ref *store.PropertyReferenceError
			switch {
			case errors.Is(err, store.ErrNotFound):
				missing()
			case errors.Is(err, store.ErrDuplicateProperty):
				groupValidation(w, "The title has already been taken.")
			case errors.As(err, &ref):
				dictionaryValidation(w, ref.Field, "The selected "+strings.ReplaceAll(ref.Field, "_", " ")+" is invalid.")
			default:
				internalError(w, err)
			}
		}
		if raw := r.PathValue("model"); raw != "" {
			var err error
			id, err = strconv.ParseInt(raw, 10, 64)
			if err != nil || id <= 0 {
				missing()
				return
			}
		}
		if r.Method == "GET" && id == 0 {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			limit, offset := int64(15), (page-1)*15
			if all {
				limit = 0
				offset = 0
			}
			list, total, err := s.Properties(r.Context(), owner, limit, offset)
			if err != nil {
				fail(err)
				return
			}
			res := []map[string]any{}
			for _, x := range list {
				res = append(res, propertyResource(x, english(r)))
			}
			if all {
				jsonResponse(w, 200, map[string]any{"data": res})
			} else {
				paginateUnits(w, r, res, page, total)
			}
			return
		}
		if r.Method == "GET" {
			x, err := s.Property(r.Context(), owner, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": propertyResource(x, english(r))})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteProperty(r.Context(), owner, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		var before store.Property
		if id != 0 {
			var err error
			before, err = s.Property(r.Context(), owner, id)
			if err != nil {
				fail(err)
				return
			}
		}
		r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
		var body map[string]any
		dec := json.NewDecoder(r.Body)
		dec.UseNumber()
		if err := dec.Decode(&body); err != nil {
			jsonResponse(w, 400, map[string]string{"message": "Invalid JSON"})
			return
		}
		var patch store.PropertyPatch
		raw, exists := body["title"]
		title, valid := raw.(string)
		title = strings.TrimSpace(title)
		if exists || id == 0 {
			switch {
			case id == 0 && (raw == nil || valid && title == ""):
				groupValidation(w, "The title field is required.")
				return
			case !valid || title == "":
				groupValidation(w, "The title field must be a string.")
				return
			case utf8.RuneCountInString(title) > 500:
				groupValidation(w, "The title field must not be greater than 500 characters.")
				return
			default:
				patch.Title = &title
			}
		}
		kind := before.Type
		if raw, exists := body["type"]; exists || id == 0 {
			v, ok := raw.(string)
			if id == 0 && (!ok || v == "") {
				dictionaryValidation(w, "type", "The type field is required.")
				return
			}
			if !ok || !slices.Contains([]string{"string", "int", "float", "bool", "dictionary"}, v) {
				dictionaryValidation(w, "type", "The selected type is invalid.")
				return
			}
			kind = v
			patch.Type = &v
		}
		for _, f := range []struct {
			key  string
			dest *store.NullableID
		}{{"group_id", &patch.Group}, {"unit_id", &patch.Unit}, {"dictionary_id", &patch.Dictionary}} {
			raw, exists := body[f.key]
			if !exists {
				continue
			}
			f.dest.Present = true
			if raw == nil || raw == "" {
				continue
			}
			var n int64
			var err error
			switch x := raw.(type) {
			case json.Number:
				n, err = x.Int64()
			case string:
				n, err = strconv.ParseInt(x, 10, 64)
			default:
				err = errors.New("not integer")
			}
			if err != nil {
				dictionaryValidation(w, f.key, fmt.Sprintf("The %s field must be an integer.", strings.ReplaceAll(f.key, "_", " ")))
				return
			}
			f.dest.Value = &n
		}
		msg := func(key, ru, en string) {
			if english(r) {
				ru = en
			}
			dictionaryValidation(w, key, ru)
		}
		if patch.Unit.Value != nil && kind != "int" && kind != "float" {
			msg("unit_id", "Единица измерения бывает только у числового свойства", "A unit only applies to a numeric property")
			return
		}
		if patch.Dictionary.Value != nil && kind != "dictionary" {
			msg("dictionary_id", "Справочник бывает только у свойства типа «Из справочника»", "A dictionary only applies to a property of the “from dictionary” type")
			return
		}
		if kind == "dictionary" && patch.Dictionary.Value == nil {
			msg("dictionary_id", "Выберите справочник для свойства типа «Из справочника»", "Choose a dictionary for a property of the “from dictionary” type")
			return
		}
		x, err := s.SaveProperty(r.Context(), owner, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		x.ValuesCount = nil
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": propertyResource(x, english(r))})
	}
}
