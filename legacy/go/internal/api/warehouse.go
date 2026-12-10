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

func intInput(x any) (int64, bool) {
	var n int64
	var err error
	switch v := x.(type) {
	case json.Number:
		n, err = v.Int64()
	case string:
		n, err = strconv.ParseInt(v, 10, 64)
	default:
		return 0, false
	}
	return n, err == nil && n > 0
}
func inputID(r *http.Request, key string) (int64, bool) {
	v := r.PathValue(key)
	if v == "" {
		return 0, true
	}
	return intInput(v)
}
func requestMap(w http.ResponseWriter, r *http.Request) (map[string]any, bool) {
	r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
	dec := json.NewDecoder(r.Body)
	dec.UseNumber()
	var body map[string]any
	if err := dec.Decode(&body); err != nil {
		jsonResponse(w, 400, map[string]string{"message": "Invalid JSON"})
		return nil, false
	}
	return body, true
}
func warehouseHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.WarehouseRepository)
		if !ok {
			internalError(w, errors.New("warehouse repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Warehouse] " + r.PathValue("model")})
		}
		fail := func(err error) {
			var ref *store.ReferenceError
			switch {
			case errors.Is(err, store.ErrNotFound):
				missing()
			case errors.Is(err, store.ErrForbidden):
				message := "Недостаточно прав для редактирования склада"
				if r.Method == "DELETE" {
					message = "Недостаточно прав для удаления склада"
				}
				jsonResponse(w, 403, map[string]string{"message": message})
			case errors.As(err, &ref):
				if ref.Field == "images" {
					dictionaryValidation(w, "images", fmt.Sprintf("Картинка с id %d не найдена", ref.ID))
				} else {
					dictionaryValidation(w, ref.Field, "The selected user id is invalid.")
				}
			default:
				internalError(w, err)
			}
		}
		if !valid {
			missing()
			return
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
			list, total, err := s.Warehouses(r.Context(), actor, limit, offset)
			if err != nil {
				fail(err)
				return
			}
			if all {
				jsonResponse(w, 200, map[string]any{"data": list})
			} else {
				paginateUnits(w, r, list, page, total)
			}
			return
		}
		if r.Method == "GET" {
			x, err := s.Warehouse(r.Context(), actor, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": x})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteWarehouse(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.Warehouse(r.Context(), actor, id); err != nil {
				fail(err)
				return
			}
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		var patch store.WarehousePatch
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
		if raw, exists := body["user_id"]; exists || id == 0 {
			n, ok := intInput(raw)
			if !ok {
				dictionaryValidation(w, "user_id", "The user id field must be an integer.")
				return
			}
			patch.UserID = &n
		}
		if id == 0 {
			if raw, exists := body["images"]; exists {
				items, ok := raw.([]any)
				if !ok || len(items) > 50 {
					dictionaryValidation(w, "images", "The images field must be an array of at most 50 items.")
					return
				}
				for i, x := range items {
					m, ok := x.(map[string]any)
					if !ok {
						dictionaryValidation(w, "images", "Invalid image entry.")
						return
					}
					n, ok := intInput(m["id"])
					if !ok {
						dictionaryValidation(w, fmt.Sprintf("images.%d.id", i), "The image id must be a positive integer.")
						return
					}
					a := store.ImageAttach{ID: n}
					if raw := m["alt"]; raw != nil {
						v, ok := raw.(string)
						if !ok || utf8.RuneCountInString(v) > 255 {
							dictionaryValidation(w, fmt.Sprintf("images.%d.alt", i), "Invalid image description.")
							return
						}
						v = strings.TrimSpace(v)
						if v != "" {
							a.Alt = &v
						}
					}
					patch.Images = append(patch.Images, a)
				}
			}
		}
		x, err := s.SaveWarehouse(r.Context(), actor, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": x})
	}
}
func grantHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.AccessRepository)
		if !ok {
			internalError(w, errors.New("access repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		fail := func(err error) {
			var ref *store.ReferenceError
			switch {
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "Not Found"})
			case errors.Is(err, store.ErrSelfGrant):
				jsonResponse(w, 422, map[string]string{"message": "Нельзя выдать права самому себе"})
			case errors.As(err, &ref):
				dictionaryValidation(w, ref.Field, "The selected "+strings.ReplaceAll(ref.Field, "_", " ")+" is invalid.")
			default:
				internalError(w, err)
			}
		}
		if !valid {
			fail(store.ErrNotFound)
			return
		}
		if r.Method == "GET" {
			list, err := s.Grants(r.Context(), actor, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": list})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteGrant(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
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
		var warehouse, user int64
		if r.Method == "POST" {
			for _, f := range []struct {
				key  string
				dest *int64
			}{{"warehouse_id", &warehouse}, {"user_id", &user}} {
				n, ok := intInput(body[f.key])
				if !ok {
					dictionaryValidation(w, f.key, "The "+strings.ReplaceAll(f.key, "_", " ")+" field must be an integer.")
					return
				}
				*f.dest = n
			}
		}
		items, ok := body["rights"].([]any)
		if !ok || len(items) == 0 {
			dictionaryValidation(w, "rights", "The rights field is required.")
			return
		}
		rights := []string{}
		for i, x := range items {
			v, ok := x.(string)
			if !ok || !slices.Contains(store.FullRights(), v) {
				dictionaryValidation(w, fmt.Sprintf("rights.%d", i), "The selected right is invalid.")
				return
			}
			rights = append(rights, v)
		}
		g, err := s.SaveGrant(r.Context(), actor, id, warehouse, user, rights, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if r.Method == "POST" {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": g})
	}
}
