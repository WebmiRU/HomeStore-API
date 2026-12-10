package api

import (
	"encoding/json"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"
)

func groupHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.GroupRepository)
		if !ok {
			internalError(w, errors.New("group repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		var id int64
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\PropertyGroup] " + r.PathValue("model")})
		}
		fail := func(err error) {
			if errors.Is(err, store.ErrNotFound) {
				missing()
			} else if errors.Is(err, store.ErrDuplicateGroup) {
				groupValidation(w, "The title has already been taken.")
			} else {
				internalError(w, err)
			}
		}
		if value := r.PathValue("model"); value != "" {
			var err error
			id, err = strconv.ParseInt(value, 10, 64)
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
			list, total, err := s.Groups(r.Context(), owner, limit, offset)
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
			g, err := s.Group(r.Context(), owner, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": g})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteGroup(r.Context(), owner, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.Group(r.Context(), owner, id); err != nil {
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
		if exists || id == 0 {
			switch {
			case id == 0 && (raw == nil || valid && v == ""):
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
		g, err := s.SaveGroup(r.Context(), owner, id, title, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		g.PropertiesCount = nil
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": g})
	}
}
func groupValidation(w http.ResponseWriter, message string) {
	jsonResponse(w, 422, map[string]any{"message": message, "errors": map[string][]string{"title": {message}}})
}
