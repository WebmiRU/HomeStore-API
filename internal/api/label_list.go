package api

import (
	"errors"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func labelListResource(x store.LabelList, en bool) map[string]any {
	m := x.Data
	if x.Relations {
		items := []map[string]any{}
		for _, i := range x.Items {
			a := itemResource(i, en)
			if x.All {
				delete(a, "code")
			}
			items = append(items, a)
		}
		m["items"] = items
		if x.All {
			list := []map[string]any{}
			for _, s := range x.Stores {
				list = append(list, map[string]any{"id": s.ID, "user_id": s.UserID, "user": s.User, "title": s.Title, "title_print": s.TitlePrint, "parent_id": s.ParentID, "warehouse_id": s.WarehouseID, "warehouse": s.Warehouse, "rights": s.Rights, "is_owner": s.IsOwner, "can_create": s.CanCreate, "can_edit": s.CanEdit, "can_delete": s.CanDelete, "created_at": s.CreatedAt, "updated_at": s.UpdatedAt, "parents": s.Parents, "images": s.Images})
			}
			m["stores"] = list
		} else {
			m["stores"] = x.Stores
		}
	}
	return m
}
func labelListHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.LabelListRepository)
		if !ok {
			internalError(w, errors.New("label list repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		fail := func(err error) {
			var ref *store.ReferenceError
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\LabelList] " + r.PathValue("model") + r.PathValue("labelList")})
			case errors.Is(err, store.ErrLabelListTitle):
				dictionaryValidation(w, "title", "The title has already been taken.")
			case errors.Is(err, store.ErrLabelCount):
				dictionaryValidation(w, "label_preset_id", "Слишком много этикеток на листе")
			case errors.As(err, &ref):
				dictionaryValidation(w, ref.Field, "The selected label preset id is invalid.")
			default:
				internalError(w, err)
			}
		}
		if strings.Contains(route, "/{labelList}/") {
			id, ok := inputID(r, "labelList")
			if !ok || id <= 0 {
				fail(store.ErrNotFound)
				return
			}
			entity := "item"
			if strings.HasSuffix(route, "/{store}") {
				entity = "store"
			}
			target, ok := inputID(r, entity)
			if !ok || target <= 0 {
				fail(store.ErrNotFound)
				return
			}
			attach := r.Method == "POST"
			if err := s.ChangeLabelListLink(r.Context(), actor, id, entity, target, attach); err != nil {
				fail(err)
				return
			}
			key := "detached"
			if attach {
				key = "attached"
			}
			jsonResponse(w, 200, map[string]bool{key: true})
			return
		}
		if !valid {
			fail(store.ErrNotFound)
			return
		}
		if r.Method == "GET" && id == 0 {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			limit, offset := int64(15), (page-1)*15
			all := route == "/label-list/all"
			if all {
				limit = 0
				offset = 0
			}
			list, total, err := s.LabelLists(r.Context(), actor, limit, offset, all)
			if err != nil {
				fail(err)
				return
			}
			out := []map[string]any{}
			for _, x := range list {
				out = append(out, labelListResource(x, english(r)))
			}
			if all {
				jsonResponse(w, 200, map[string]any{"data": out})
			} else {
				paginateUnits(w, r, out, page, total)
			}
			return
		}
		if r.Method == "GET" {
			x, err := s.LabelList(r.Context(), actor, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": labelListResource(x, english(r))})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteLabelList(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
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
		if route == "/label-list/blank" {
			preset, ok := intInput(body["label_preset_id"])
			if !ok {
				dictionaryValidation(w, "label_preset_id", "Не указан шаблон этикеток")
				return
			}
			x, err := s.BlankLabelList(r.Context(), actor, preset, clientIP(r), r.UserAgent())
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 201, map[string]any{"data": labelListResource(x, english(r))})
			return
		}
		var patch store.LabelListPatch
		if raw, exists := body["title"]; exists || id == 0 {
			v, ok := raw.(string)
			v = strings.TrimSpace(v)
			if !ok || v == "" || utf8.RuneCountInString(v) > 500 {
				dictionaryValidation(w, "title", "Invalid title.")
				return
			}
			patch.Title = &v
		}
		if raw, exists := body["label_preset_id"]; exists || id == 0 {
			n, ok := intInput(raw)
			if !ok {
				dictionaryValidation(w, "label_preset_id", "The label preset id field must be an integer.")
				return
			}
			patch.Preset = store.NullableID{Present: true, Value: &n}
		}
		if raw, exists := body["print_all_codes"]; exists {
			v, ok := boolInput(raw)
			if !ok {
				dictionaryValidation(w, "print_all_codes", "The print all codes field must be true or false.")
				return
			}
			patch.PrintAll = &v
		}
		x, err := s.SaveLabelList(r.Context(), actor, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": labelListResource(x, english(r))})
	}
}
