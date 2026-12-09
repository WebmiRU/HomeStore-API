package api

import (
	"errors"
	"net/http"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func contentsHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.ContentsRepository)
		if !ok {
			internalError(w, errors.New("contents repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		warehouse := strings.HasPrefix(route, "/warehouse/")
		model := "Store"
		if warehouse {
			model = "Warehouse"
		}
		fail := func(err error) {
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\" + model + "] " + r.PathValue("model")})
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			default:
				internalError(w, err)
			}
		}
		if !valid || id == 0 {
			fail(store.ErrNotFound)
			return
		}
		var data any
		var err error
		if strings.HasSuffix(route, "/items") {
			data, err = s.ContentsItems(r.Context(), actor, id)
		} else {
			data, err = s.Contents(r.Context(), actor, id, warehouse)
		}
		if err != nil {
			fail(err)
			return
		}
		jsonResponse(w, 200, map[string]any{"data": data})
	}
}
