package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func unitHandler(repo store.Repository, method string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		units, ok := repo.(store.UnitRepository)
		if !ok {
			internalError(w, errors.New("unit repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		var id int64
		if value := r.PathValue("model"); value != "" {
			var err error
			id, err = strconv.ParseInt(value, 10, 64)
			if err != nil || id <= 0 {
				unitMissing(w, value)
				return
			}
		}
		fail := func(err error) {
			if errors.Is(err, store.ErrNotFound) {
				unitMissing(w, r.PathValue("model"))
			} else if errors.Is(err, store.ErrDuplicateUnit) {
				unitValidation(w, map[string][]string{"title_short": {"The title short has already been taken."}})
			} else {
				internalError(w, err)
			}
		}
		if method == "GET" && id == 0 {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			data, total, err := units.UnitDetails(r.Context(), owner, 15, (page-1)*15)
			if err != nil {
				fail(err)
				return
			}
			paginateUnits(w, r, data, page, total)
			return
		}
		if method == "GET" {
			data, err := units.UnitDetail(r.Context(), owner, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": data})
			return
		}
		if method == "DELETE" {
			if err := units.DeleteUnit(r.Context(), owner, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		// Laravel route binding checks ownership before request validation.
		if id != 0 {
			if _, err := units.UnitDetail(r.Context(), owner, id); err != nil {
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
		var patch store.UnitPatch
		messages := map[string][]string{}
		for _, field := range []struct {
			key, label string
			max        int
			dest       **string
		}{{"title_short", "title short", 16, &patch.Short}, {"title_full", "title full", 255, &patch.Full}} {
			raw, exists := body[field.key]
			v, valid := raw.(string)
			v = strings.TrimSpace(v)
			if !exists && id != 0 {
				continue
			}
			switch {
			case id == 0 && (raw == nil || valid && v == ""):
				messages[field.key] = []string{"The " + field.label + " field is required."}
			case !valid || v == "":
				messages[field.key] = []string{"The " + field.label + " field must be a string."}
			case utf8.RuneCountInString(v) > field.max:
				messages[field.key] = []string{fmt.Sprintf("The %s field must not be greater than %d characters.", field.label, field.max)}
			default:
				*field.dest = &v
			}
		}
		if len(messages) > 0 {
			unitValidation(w, messages)
			return
		}
		u, err := units.SaveUnit(r.Context(), owner, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		data := map[string]any{"id": u.ID, "user_id": u.UserID, "user": u.User, "title_short": u.TitleShort, "title_full": u.TitleFull, "created_at": u.CreatedAt, "updated_at": u.UpdatedAt}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": data})
	}
}
func unitMissing(w http.ResponseWriter, id string) {
	jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\Unit] " + id})
}
func unitValidation(w http.ResponseWriter, errors map[string][]string) {
	message := ""
	for _, key := range []string{"title_short", "title_full"} {
		if len(errors[key]) > 0 {
			message = errors[key][0]
			break
		}
	}
	if len(errors) > 1 {
		message += " (and 1 more error)"
	}
	jsonResponse(w, 422, map[string]any{"message": message, "errors": errors})
}
func paginateUnits[T any](w http.ResponseWriter, r *http.Request, data []T, page, total int64) {
	paginate(w, r, data, page, total, 15)
}
func paginate[T any](w http.ResponseWriter, r *http.Request, data []T, page, total, perPage int64) {
	paginateExtra(w, r, data, page, total, perPage, nil)
}
func paginateExtra[T any](w http.ResponseWriter, r *http.Request, data []T, page, total, perPage int64, extra map[string]any) {
	last := max(int64(1), (total+perPage-1)/perPage)
	scheme := "http"
	if r.TLS != nil {
		scheme = "https"
	}
	base := scheme + "://" + r.Host + r.URL.Path
	url := func(n int64) string { return base + "?page=" + strconv.FormatInt(n, 10) }
	var prev, next, from, to any
	if page > 1 {
		prev = url(page - 1)
	}
	if page < last {
		next = url(page + 1)
	}
	if len(data) > 0 {
		from = (page-1)*perPage + 1
		to = (page-1)*perPage + int64(len(data))
	}
	link := func(u any, label string, active bool) map[string]any {
		return map[string]any{"url": u, "label": label, "active": active}
	}
	links := []map[string]any{link(prev, "&laquo; Previous", false)}
	// Laravel's window shows all pages for small lists and a bounded window
	// for large ones. Exact large-window compatibility has its own pending test.
	if last <= 12 {
		for i := int64(1); i <= last; i++ {
			links = append(links, link(url(i), strconv.FormatInt(i, 10), i == page))
		}
	} else {
		var previous int64
		indices := map[int64]bool{1: true, 2: true, last - 1: true, last: true}
		for i := max(int64(1), page-3); i <= min(last, page+3); i++ {
			indices[i] = true
		}
		ordered := make([]int64, 0, len(indices))
		for i := range indices {
			if i >= 1 && i <= last {
				ordered = append(ordered, i)
			}
		}
		slices.Sort(ordered)
		for _, i := range ordered {
			if previous != 0 && i > previous+1 {
				links = append(links, link(nil, "...", false))
			}
			links = append(links, link(url(i), strconv.FormatInt(i, 10), i == page))
			previous = i
		}
	}
	links = append(links, link(next, "Next &raquo;", false))
	result := map[string]any{"data": data, "links": map[string]any{"first": url(1), "last": url(last), "prev": prev, "next": next}, "meta": map[string]any{"current_page": page, "from": from, "last_page": last, "links": links, "path": base, "per_page": perPage, "to": to, "total": total}}
	for k, v := range extra {
		result[k] = v
	}
	jsonResponse(w, 200, result)
}
