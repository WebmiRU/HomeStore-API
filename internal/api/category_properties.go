package api

import (
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
)

func categoryPropertiesHandler(repo store.Repository) http.HandlerFunc {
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
		if !valid || id == 0 {
			missing()
			return
		}
		list, err := s.CategoryProperties(r.Context(), owner, id)
		if errors.Is(err, store.ErrNotFound) {
			missing()
			return
		}
		if err != nil {
			internalError(w, err)
			return
		}
		result := make([]map[string]any, 0, len(list))
		for _, x := range list {
			result = append(result, propertyResource(x, english(r)))
		}
		jsonResponse(w, 200, map[string]any{"data": result})
	}
}
