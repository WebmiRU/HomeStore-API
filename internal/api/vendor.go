package api

import (
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"strconv"
	"strings"
	"unicode/utf8"
)

func vendorHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.VendorRepository)
		if !ok {
			internalError(w, errors.New("vendor repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Vendor] " + r.PathValue("model")})
		}
		fail := func(err error) {
			if errors.Is(err, store.ErrNotFound) {
				missing()
			} else if errors.Is(err, store.ErrDuplicateVendor) {
				groupValidation(w, "The title has already been taken.")
			} else {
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
			list, total, err := s.Vendors(r.Context(), owner, limit, offset)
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
			v, err := s.Vendor(r.Context(), owner, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": v})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteVendor(r.Context(), owner, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.Vendor(r.Context(), owner, id); err != nil {
				fail(err)
				return
			}
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		var patch store.VendorPatch
		raw, present := body["title"]
		title, valid := raw.(string)
		title = strings.TrimSpace(title)
		if present || id == 0 {
			switch {
			case title == "" && valid || raw == nil:
				groupValidation(w, "The title field is required.")
				return
			case !valid:
				groupValidation(w, "The title field must be a string.")
				return
			case utf8.RuneCountInString(title) > 500:
				groupValidation(w, "The title field must not be greater than 500 characters.")
				return
			default:
				patch.Title = &title
			}
		}
		if raw, present := body["description"]; present {
			patch.DescriptionPresent = true
			if raw != nil {
				value, valid := raw.(string)
				if !valid {
					dictionaryValidation(w, "description", "The description field must be a string.")
					return
				}
				value = strings.TrimSpace(value)
				if utf8.RuneCountInString(value) > 5000 {
					dictionaryValidation(w, "description", "The description field must not be greater than 5000 characters.")
					return
				}
				if value != "" {
					patch.Description = &value
				}
			}
		}
		v, err := s.SaveVendor(r.Context(), owner, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": v})
	}
}
