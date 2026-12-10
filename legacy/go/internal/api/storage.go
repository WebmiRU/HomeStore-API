package api

import (
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"
)

func storageHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.StorageRepository)
		if !ok {
			internalError(w, errors.New("storage repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Store] " + r.PathValue("model")})
		}
		fail := func(err error) {
			var ref *store.ReferenceError
			switch {
			case errors.Is(err, store.ErrNotFound):
				missing()
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.Is(err, store.ErrStoreCycle):
				dictionaryValidation(w, "parent_id", "Хранилище не может находиться внутри самого себя")
			case errors.Is(err, store.ErrStoreLocation):
				dictionaryValidation(w, "warehouse_id", "Выберите склад или родительское хранилище")
			case errors.Is(err, store.ErrCodeStoreConflict):
				dictionaryValidation(w, "code", "Код уже привязан к другому хранилищу")
			case errors.Is(err, store.ErrCodeItemConflict):
				dictionaryValidation(w, "code", "Код уже привязан к предмету")
			case errors.As(err, &ref):
				if ref.Field == "images" {
					dictionaryValidation(w, "images", fmt.Sprintf("Картинка с id %d не найдена", ref.ID))
				} else {
					dictionaryValidation(w, ref.Field, "The selected "+strings.ReplaceAll(ref.Field, "_", " ")+" is invalid.")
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
			list, total, err := s.Storages(r.Context(), actor, limit, offset)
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
			x, err := s.Storage(r.Context(), actor, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": x})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteStorage(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.Storage(r.Context(), actor, id); err != nil {
				fail(err)
				return
			}
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		var patch store.StoragePatch
		raw, present := body["title"]
		title, valid := raw.(string)
		title = strings.TrimSpace(title)
		if present || id == 0 {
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
		for _, field := range []struct {
			name string
			dest *store.NullableID
		}{{"parent_id", &patch.Parent}, {"warehouse_id", &patch.Warehouse}} {
			raw, exists := body[field.name]
			if !exists {
				continue
			}
			field.dest.Present = true
			if raw == nil || raw == "" {
				continue
			}
			n, ok := intInput(raw)
			if !ok {
				dictionaryValidation(w, field.name, "The "+strings.ReplaceAll(field.name, "_", " ")+" field must be an integer.")
				return
			}
			field.dest.Value = &n
		}
		for _, field := range []struct {
			name string
			dest *store.NullableString
			max  int
		}{{"title_print", &patch.TitlePrint, 500}, {"code", &patch.Code, 256}} {
			raw, exists := body[field.name]
			if !exists {
				continue
			}
			field.dest.Present = true
			if raw == nil {
				continue
			}
			v, valid := raw.(string)
			if !valid {
				dictionaryValidation(w, field.name, "The "+strings.ReplaceAll(field.name, "_", " ")+" field must be a string.")
				return
			}
			v = strings.TrimSpace(v)
			if v == "" {
				continue
			}
			n := utf8.RuneCountInString(v)
			if n > field.max {
				dictionaryValidation(w, field.name, fmt.Sprintf("The %s field must not be greater than %d characters.", strings.ReplaceAll(field.name, "_", " "), field.max))
				return
			}
			if field.name == "code" && n < 8 {
				dictionaryValidation(w, "code", "The code field must be at least 8 characters.")
				return
			}
			field.dest.Value = &v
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
		x, err := s.SaveStorage(r.Context(), actor, id, patch, clientIP(r), r.UserAgent())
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
