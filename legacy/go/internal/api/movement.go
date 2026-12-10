package api

import (
	"errors"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func movementFilter(r *http.Request, history bool) store.MovementFilter {
	q := r.URL.Query()
	page, _ := strconv.ParseInt(q.Get("page"), 10, 64)
	if page < 1 || page > 1<<40 {
		page = 1
	}
	limit := int64(50)
	if n, err := strconv.ParseInt(q.Get("per_page"), 10, 64); err == nil {
		limit = min(max(n, 10), 200)
	}
	f := store.MovementFilter{Limit: limit, Offset: (page - 1) * limit}
	if history {
		id, ok := inputID(r, "model")
		if ok && id > 0 {
			f.ItemID = &id
		}
		return f
	}
	f.Direction = strings.TrimSpace(q.Get("direction"))
	f.Comment = strings.TrimSpace(q.Get("comment"))
	if id, err := strconv.ParseInt(q.Get("item_id"), 10, 64); err == nil && id != 0 {
		f.ItemID = &id
	}
	truth := func(k string) bool {
		switch strings.ToLower(q.Get(k)) {
		case "1", "true", "on", "yes":
			return true
		}
		return false
	}
	f.OnlyReversals = truth("only_reversals")
	f.OnlyReversed = truth("only_reversed")
	f.OnlyActive = truth("only_active")
	now := time.Now().UTC()
	day := time.Date(now.Year(), now.Month(), now.Day(), 0, 0, 0, 0, time.UTC)
	date := func(t time.Time) string { return t.Format("2006-01-02 15:04:05") }
	switch q.Get("period") {
	case "today":
		f.From = date(day)
		f.To = date(day.AddDate(0, 0, 1).Add(-time.Second))
	case "week":
		start := day.AddDate(0, 0, -(int(day.Weekday())+6)%7)
		f.From = date(start)
		f.To = date(start.AddDate(0, 0, 7).Add(-time.Second))
	case "month":
		start := time.Date(day.Year(), day.Month(), 1, 0, 0, 0, 0, time.UTC)
		f.From = date(start)
		f.To = date(start.AddDate(0, 1, 0).Add(-time.Second))
	case "custom":
		if t, err := time.Parse("2006-01-02", q.Get("date_from")); err == nil {
			f.From = date(t)
		}
		if t, err := time.Parse("2006-01-02", q.Get("date_to")); err == nil {
			f.To = date(t.AddDate(0, 0, 1).Add(-time.Second))
		}
	}
	return f
}
func movementReadHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.MovementRepository)
		if !ok {
			internalError(w, errors.New("movement repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		if !valid {
			jsonResponse(w, 404, map[string]string{"message": "Not Found"})
			return
		}
		if route == "/stock-operation/{model}" {
			x, err := s.Movement(r.Context(), actor, id)
			if errors.Is(err, store.ErrNotFound) {
				jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\StockOperation] " + r.PathValue("model")})
				return
			}
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": x})
			return
		}
		f := movementFilter(r, route == "/item/{model}/movements")
		if route == "/stock-operation/summary" {
			x, err := s.MovementSummary(r.Context(), actor, f)
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, x)
			return
		}
		list, total, err := s.Movements(r.Context(), actor, f)
		if err != nil {
			internalError(w, err)
			return
		}
		paginateMovement(w, r, list, f.Offset/f.Limit+1, total, f.Limit)
	}
}

// Laravel's withQueryString retains journal filters across pagination.
func paginateMovement(w http.ResponseWriter, r *http.Request, data []map[string]any, page, total, perPage int64) {
	last := max(int64(1), (total+perPage-1)/perPage)
	scheme := "http"
	if r.TLS != nil {
		scheme = "https"
	}
	base := scheme + "://" + r.Host + r.URL.Path
	url := func(n int64) string {
		q := r.URL.Query()
		q.Set("page", strconv.FormatInt(n, 10))
		return base + "?" + q.Encode()
	}
	var prev, next, prevPage, nextPage, from, to any
	if page > 1 {
		prev = url(page - 1)
		prevPage = page - 1
	}
	if page < last {
		next = url(page + 1)
		nextPage = page + 1
	}
	if len(data) > 0 {
		from = (page-1)*perPage + 1
		to = (page-1)*perPage + int64(len(data))
	}
	link := func(u any, label string, n any, active bool) map[string]any {
		return map[string]any{"url": u, "label": label, "page": n, "active": active}
	}
	links := []map[string]any{link(prev, "pagination.previous", prevPage, false)}
	previous := int64(0)
	if last <= 12 {
		for i := int64(1); i <= last; i++ {
			links = append(links, link(url(i), strconv.FormatInt(i, 10), i, i == page))
		}
	} else {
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
			if previous > 0 && i > previous+1 {
				links = append(links, link(nil, "...", nil, false))
			}
			links = append(links, link(url(i), strconv.FormatInt(i, 10), i, i == page))
			previous = i
		}
	}
	links = append(links, link(next, "pagination.next", nextPage, false))
	jsonResponse(w, 200, map[string]any{"data": data, "links": map[string]any{"first": url(1), "last": url(last), "prev": prev, "next": next}, "meta": map[string]any{"current_page": page, "from": from, "last_page": last, "links": links, "path": base, "per_page": perPage, "to": to, "total": total}})
}
