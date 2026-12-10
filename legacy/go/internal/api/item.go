package api

import (
	"errors"
	"net/http"
	"slices"
	"strconv"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func itemResource(x store.ItemView, en bool) map[string]any {
	payload := map[string]any{"id": x.ID, "user_id": x.OwnerID, "title": x.Title, "title_print": x.TitlePrint, "store_id": x.StoreID, "category_id": x.CategoryID, "vendor_id": x.VendorID, "quantity": x.Quantity, "release_code_on_writeoff": x.ReleaseCode, "partial_writeoff": x.PartialWriteoff, "created_at": x.CreatedAt, "updated_at": x.UpdatedAt}
	if x.User != nil {
		payload["user"] = x.User
	}
	m := map[string]any{"type": "item", "rights": x.Rights, "is_owner": x.IsOwner, "can_edit": slices.Contains(x.Rights, "edit"), "can_delete": slices.Contains(x.Rights, "delete"), "code": x.Code, "payload": payload, "vendor": x.Vendor, "category": x.Category, "store": x.Store, "images": x.Images, "partial": x.Partial}
	if x.Conflicts != nil {
		m["conflicts"] = x.Conflicts
	}
	if x.Detail {
		for _, p := range x.Properties {
			if prop, ok := p["property"].(map[string]any); ok {
				kind, _ := prop["type"].(string)
				prop["type_label"] = propertyResource(store.Property{Type: kind}, en)["type_label"]
			}
		}
		m["codes"] = x.Codes
		m["properties"] = x.Properties
	}
	return m
}
func itemReadHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.ItemReadRepository)
		if !ok {
			internalError(w, errors.New("item repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Item] " + r.PathValue("model")})
		}
		if !valid {
			missing()
			return
		}
		if id != 0 {
			x, err := s.Item(r.Context(), actor, id)
			if errors.Is(err, store.ErrNotFound) {
				missing()
				return
			}
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": itemResource(x, english(r))})
			return
		}
		page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
		if page < 1 || page > 1<<40 {
			page = 1
		}
		perPage := int64(10)
		if n, err := strconv.ParseInt(r.URL.Query().Get("per_page"), 10, 64); err == nil && n > 0 {
			perPage = min(n, 100)
		}
		f := store.ItemFilter{Limit: perPage, Offset: (page - 1) * perPage}
		for _, x := range []struct {
			key  string
			dest **int64
		}{{"category_id", &f.CategoryID}, {"vendor_id", &f.VendorID}, {"store_id", &f.StoreID}} {
			if raw := r.URL.Query().Get(x.key); raw != "" {
				n, _ := strconv.ParseInt(raw, 10, 64)
				*x.dest = &n
			}
		}
		list, total, err := s.Items(r.Context(), actor, f)
		if err != nil {
			internalError(w, err)
			return
		}
		out := []map[string]any{}
		for _, x := range list {
			out = append(out, itemResource(x, english(r)))
		}
		paginate(w, r, out, page, total, perPage)
	}
}
