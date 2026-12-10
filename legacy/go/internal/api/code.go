package api

import (
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/google/uuid"
	"net/http"
	"strconv"
	"strings"
	"time"
)

func codeUUIDHandler(w http.ResponseWriter, r *http.Request) {
	id, err := uuid.NewV7()
	if err != nil {
		internalError(w, err)
		return
	}
	w.Header().Set("Content-Type", "text/html; charset=UTF-8")
	_, _ = w.Write([]byte(id.String()))
}
func orphanAge(w http.ResponseWriter, r *http.Request) (int, bool) {
	raw, exists := r.URL.Query()["older_than_days"]
	if !exists {
		return 0, true
	}
	n, err := strconv.Atoi(raw[0])
	if err != nil {
		message := "Число дней должно быть целым"
		if english(r) {
			message = "The number of days must be a whole number"
		}
		dictionaryValidation(w, "older_than_days", message)
		return 0, false
	}
	if n < 0 {
		message := "Число дней не может быть отрицательным"
		if english(r) {
			message = "The number of days cannot be negative"
		}
		dictionaryValidation(w, "older_than_days", message)
		return 0, false
	}
	if n > 36500 {
		dictionaryValidation(w, "older_than_days", "The older than days field must not be greater than 36500.")
		return 0, false
	}
	return n, true
}
func orphanCodesHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.CodeRepository)
		if !ok {
			internalError(w, errors.New("code repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		days, ok := orphanAge(w, r)
		if !ok {
			return
		}
		now := time.Now()
		if r.Method == "DELETE" {
			n, err := s.DeleteOrphanCodes(r.Context(), actor, days, now)
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]int64{"deleted": n})
			return
		}
		out, err := s.OrphanCodes(r.Context(), actor, now)
		if err != nil {
			internalError(w, err)
			return
		}
		if english(r) {
			out.Buckets[len(out.Buckets)-1].Label = "all, regardless of age"
		}
		jsonResponse(w, 200, out)
	}
}
func codeConflictsHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.CodeRepository)
		if !ok {
			internalError(w, errors.New("code repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		perPage := int64(25)
		if raw := r.URL.Query().Get("per_page"); raw != "" {
			if n, err := strconv.ParseInt(raw, 10, 64); err == nil {
				perPage = n
			}
		}
		perPage = min(max(perPage, 1), 100)
		page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
		page = max(page, 1)
		if page > 1<<40 {
			page = 1
		}
		list, total, err := s.CodeConflicts(r.Context(), actor, perPage, (page-1)*perPage)
		if err != nil {
			internalError(w, err)
			return
		}
		last := max((total+perPage-1)/perPage, 1)
		jsonResponse(w, 200, map[string]any{"data": list, "meta": map[string]int64{"current_page": page, "per_page": perPage, "total": total, "last_page": last}})
	}
}

func codeSearchHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.CodeRepository)
		if !ok {
			internalError(w, errors.New("code repository unavailable"))
			return
		}
		code := strings.TrimSpace(r.URL.Query().Get("q"))
		if len(code) < 8 || len(code) > 256 {
			jsonResponse(w, 400, map[string]string{"error": "Invalid code length"})
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		out, err := s.SearchCode(r.Context(), actor, code)
		if errors.Is(err, store.ErrNotFound) {
			jsonResponse(w, 404, map[string]string{"error": "Not found"})
			return
		}
		if err != nil {
			internalError(w, err)
			return
		}
		jsonResponse(w, 200, out)
	}
}
