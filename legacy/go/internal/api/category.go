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

func categoryHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.CategoryRepository)
		if !ok {
			internalError(w, errors.New("category repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Category] " + r.PathValue("model")})
		}
		fail := func(err error) {
			var ref *store.ReferenceError
			switch {
			case errors.Is(err, store.ErrNotFound):
				missing()
			case errors.Is(err, store.ErrDuplicateCategory):
				groupValidation(w, "В этом разделе уже есть категория с таким названием")
			case errors.Is(err, store.ErrCategorySelf):
				jsonResponse(w, 422, map[string]string{"message": "Категория не может быть родителем самой себя"})
			case errors.Is(err, store.ErrCategoryCycle):
				jsonResponse(w, 422, map[string]string{"message": "Нельзя вложить категорию в её же вложенную категорию"})
			case errors.As(err, &ref):
				if ref.Field == "images" {
					dictionaryValidation(w, "images", fmt.Sprintf("Картинка с id %d не найдена", ref.ID))
				} else {
					dictionaryValidation(w, "parent_id", "The selected parent id is invalid.")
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
			list, total, err := s.Categories(r.Context(), owner, limit, offset)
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
			c, err := s.Category(r.Context(), owner, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": c})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteCategory(r.Context(), owner, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.Category(r.Context(), owner, id); err != nil {
				fail(err)
				return
			}
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		var patch store.CategoryPatch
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
		if raw, present := body["parent_id"]; present {
			patch.Parent.Present = true
			if raw != nil {
				n, ok := intInput(raw)
				if !ok {
					dictionaryValidation(w, "parent_id", "The parent id field must be an integer.")
					return
				}
				patch.Parent.Value = &n
			}
		}
		if raw, present := body["images"]; present {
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
		c, err := s.SaveCategory(r.Context(), owner, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": c})
	}
}
