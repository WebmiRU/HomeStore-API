package api

import (
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"unicode/utf8"
)

func searchHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.SearchRepository)
		if !ok {
			internalError(w, errors.New("search repository unavailable"))
			return
		}
		q := r.URL.Query().Get("q")
		if utf8.RuneCountInString(q) > 1000 {
			dictionaryValidation(w, "q", "The query must not exceed 1000 characters.")
			return
		}
		result, err := s.Search(r.Context(), r.Context().Value(ownerKey{}).(int64), q)
		if err != nil {
			internalError(w, err)
			return
		}
		jsonResponse(w, 200, map[string]any{"data": result})
	}
}
