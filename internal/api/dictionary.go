package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"
)

func dictionaryHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.DictionaryRepository)
		if !ok {
			internalError(w, errors.New("dictionary repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		var id, value int64
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Dictionary] " + r.PathValue("model")})
		}
		fail := func(err error) {
			if errors.Is(err, store.ErrNotFound) {
				missing()
			} else if errors.Is(err, store.ErrDuplicateDictionary) || errors.Is(err, store.ErrDuplicateValue) {
				groupValidation(w, "The title has already been taken.")
			} else {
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
		if raw := r.PathValue("value"); raw != "" {
			var err error
			value, err = strconv.ParseInt(raw, 10, 64)
			if err != nil || value <= 0 {
				missing()
				return
			}
		}
		isValue := strings.Contains(route, "/values")
		if r.Method == "GET" && id == 0 {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			limit, offset := int64(15), (page-1)*15
			if route == "/dictionary/all" {
				limit = 0
				offset = 0
			}
			list, total, err := s.Dictionaries(r.Context(), owner, limit, offset)
			if err != nil {
				fail(err)
				return
			}
			if limit == 0 {
				jsonResponse(w, 200, map[string]any{"data": list})
			} else {
				paginateUnits(w, r, list, page, total)
			}
			return
		}
		if r.Method == "GET" {
			if isValue {
				v, err := s.DictionaryValues(r.Context(), owner, id)
				if err != nil {
					fail(err)
					return
				}
				jsonResponse(w, 200, map[string]any{"data": v})
			} else {
				x, err := s.Dictionary(r.Context(), owner, id)
				if err != nil {
					fail(err)
					return
				}
				jsonResponse(w, 200, map[string]any{"data": x})
			}
			return
		}
		if r.Method == "DELETE" {
			var err error
			if isValue {
				err = s.DeleteDictionaryValue(r.Context(), owner, id, value, clientIP(r), r.UserAgent())
			} else {
				err = s.DeleteDictionary(r.Context(), owner, id, clientIP(r), r.UserAgent())
			}
			if err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.Dictionary(r.Context(), owner, id); err != nil {
				fail(err)
				return
			}
		}
		r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
		var body map[string]any
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			jsonResponse(w, 400, map[string]string{"message": "Invalid JSON"})
			return
		}
		var title *string
		raw, exists := body["title"]
		v, valid := raw.(string)
		v = strings.TrimSpace(v)
		if exists || r.Method == "POST" {
			switch {
			case r.Method == "POST" && (raw == nil || valid && v == ""):
				groupValidation(w, "The title field is required.")
				return
			case !valid || v == "":
				groupValidation(w, "The title field must be a string.")
				return
			case utf8.RuneCountInString(v) > 500:
				groupValidation(w, "The title field must not be greater than 500 characters.")
				return
			default:
				title = &v
			}
		}
		var values []string
		if !isValue && id == 0 {
			if raw, exists := body["values"]; exists {
				items, ok := raw.([]any)
				if !ok {
					dictionaryValidation(w, "values", "The values field must be an array.")
					return
				}
				if len(items) > 200 {
					dictionaryValidation(w, "values", "The values field must not have more than 200 items.")
					return
				}
				seen := map[string]bool{}
				for i, item := range items {
					key := fmt.Sprintf("values.%d", i)
					x, ok := item.(string)
					x = strings.TrimSpace(x)
					switch {
					case item == nil || ok && x == "":
						dictionaryValidation(w, key, "The "+key+" field is required.")
						return
					case !ok:
						dictionaryValidation(w, key, "The "+key+" field must be a string.")
						return
					case utf8.RuneCountInString(x) > 500:
						dictionaryValidation(w, key, "The "+key+" field must not be greater than 500 characters.")
						return
					case seen[x]:
						dictionaryValidation(w, key, "The "+key+" field has a duplicate value.")
						return
					}
					seen[x] = true
					values = append(values, x)
				}
			}
		}
		status := 200
		if r.Method == "POST" {
			status = 201
		}
		if isValue {
			x, err := s.SaveDictionaryValue(r.Context(), owner, id, value, title, clientIP(r), r.UserAgent())
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, status, map[string]any{"data": x})
		} else {
			x, err := s.SaveDictionary(r.Context(), owner, id, title, values, clientIP(r), r.UserAgent())
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, status, map[string]any{"data": x})
		}
	}
}
func dictionaryValidation(w http.ResponseWriter, key, message string) {
	jsonResponse(w, 422, map[string]any{"message": message, "errors": map[string][]string{key: {message}}})
}
