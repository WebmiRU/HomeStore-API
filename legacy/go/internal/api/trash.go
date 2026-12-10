package api

import (
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"strconv"
)

func trashHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.TrashRepository)
		if !ok {
			internalError(w, errors.New("trash repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		section := r.PathValue("section")
		fail := func(err error) {
			if errors.Is(err, store.ErrNotFound) {
				jsonResponse(w, 404, map[string]string{"message": "Неизвестный раздел корзины: " + section})
			} else if errors.Is(err, store.ErrForbidden) {
				jsonResponse(w, 403, map[string]string{"message": "Эти записи нельзя удалить окончательно"})
			} else {
				internalError(w, err)
			}
		}
		if route == "/trash/counts" {
			counts, err := s.TrashCounts(r.Context(), actor)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"counts": counts})
			return
		}
		if r.Method == "GET" {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			out, total, err := s.TrashList(r.Context(), actor, section, 50, (page-1)*50)
			if err != nil {
				fail(err)
				return
			}
			paginateExtra(w, r, out, page, total, 50, map[string]any{"can_purge": section != "user"})
			return
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		raw, ok := body["ids"].([]any)
		if !ok || len(raw) < 1 || len(raw) > 200 {
			dictionaryValidation(w, "ids", "Необходимо выбрать от 1 до 200 записей")
			return
		}
		ids := []int64{}
		for _, v := range raw {
			n, ok := signedIntInput(v)
			if !ok || n <= 0 {
				dictionaryValidation(w, "ids", "The ids must be positive integers.")
				return
			}
			ids = append(ids, n)
		}
		if route == "/trash/{section}/purge" {
			titles, err := s.TrashPurge(r.Context(), actor, section, ids)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"purged": len(titles), "titles": titles})
			return
		}
		n, failed, err := s.TrashRestore(r.Context(), actor, section, ids)
		if err != nil {
			fail(err)
			return
		}
		var failures any = failed
		if len(failed) == 0 {
			failures = []any{}
		}
		jsonResponse(w, 200, map[string]any{"restored": n, "failed": failures})
	}
}
