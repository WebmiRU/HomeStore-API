package api

import (
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"
)

func auditHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.AuditRepository)
		if !ok {
			internalError(w, errors.New("audit repository unavailable"))
			return
		}
		q := r.URL.Query()
		actor := r.Context().Value(ownerKey{}).(int64)
		f := store.AuditFilter{Action: q.Get("action"), Entity: q.Get("entity_type")}
		if f.Entity != "" && !slices.Contains([]string{"item", "store", "warehouse", "label_preset", "label_list", "access_grant", "user", "category", "property", "property_group", "dictionary", "dictionary_value", "unit", "vendor"}, f.Entity) {
			dictionaryValidation(w, "entity_type", "Unknown entity type")
			return
		}
		for _, v := range []struct {
			name string
			dest **int64
		}{{"user_id", &f.Actor}, {"entity_id", &f.EntityID}} {
			if raw := q.Get(v.name); raw != "" {
				n, err := strconv.ParseInt(raw, 10, 64)
				if err != nil || n <= 0 {
					dictionaryValidation(w, v.name, "The field must be a positive integer.")
					return
				}
				*v.dest = &n
			}
		}
		for _, v := range []struct {
			name string
			dest **time.Time
		}{{"date_from", &f.From}, {"date_to", &f.To}} {
			if raw := q.Get(v.name); raw != "" {
				var t time.Time
				var err error
				for _, layout := range []string{time.RFC3339Nano, "2006-01-02 15:04:05", "2006-01-02 15:04", "2006-01-02"} {
					t, err = time.Parse(layout, raw)
					if err == nil {
						break
					}
				}
				if err != nil {
					dictionaryValidation(w, v.name, "The field must be a valid date.")
					return
				}
				*v.dest = &t
			}
		}
		if f.From != nil && f.To != nil && f.From.After(*f.To) {
			dictionaryValidation(w, "date_to", "The date to must not precede date from.")
			return
		}
		ctx := r.Context()
		if route == "/audit-log" {
			page, _ := strconv.ParseInt(q.Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			per, _ := strconv.ParseInt(q.Get("per_page"), 10, 64)
			if per <= 0 {
				per = 25
			}
			per = min(per, 200)
			rows, total, err := s.AuditEntries(ctx, actor, f, per, (page-1)*per)
			if err != nil {
				internalError(w, err)
				return
			}
			paginate(w, r, rows, page, total, per)
			return
		}
		if route == "/audit-log/stats" {
			groups := []string{}
			for _, g := range strings.Split(q.Get("group_by"), ",") {
				g = strings.TrimSpace(g)
				if !slices.Contains([]string{"day", "action", "entity"}, g) {
					dictionaryValidation(w, "group_by", "Unknown grouping.")
					return
				}
				if !slices.Contains(groups, g) {
					groups = append(groups, g)
				}
			}
			if slices.Contains(groups, "action") && slices.Contains(groups, "entity") {
				dictionaryValidation(w, "group_by", "Cannot group by action and entity together.")
				return
			}
			gran := q.Get("granularity")
			if gran == "" {
				gran = "day"
			}
			if gran != "day" && gran != "hour" {
				dictionaryValidation(w, "granularity", "Invalid granularity.")
				return
			}
			tz := 0
			if raw := q.Get("tz_offset"); raw != "" {
				n, err := strconv.Atoi(raw)
				if err != nil || n < -840 || n > 840 {
					dictionaryValidation(w, "tz_offset", "Invalid timezone offset.")
					return
				}
				tz = n
			}
			rows, err := s.AuditStats(ctx, actor, f, groups, gran, tz)
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": rows})
			return
		}
		if f.Entity == "" || f.EntityID == nil {
			dictionaryValidation(w, "entity_id", "The entity type and ID are required.")
			return
		}
		if route == "/audit-log/balance" {
			out, err := s.AuditBalance(ctx, actor, f)
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, out)
			return
		}
		rows, err := s.AuditPartialSummary(ctx, actor, f)
		if err != nil {
			internalError(w, err)
			return
		}
		jsonResponse(w, 200, map[string]any{"data": rows})
	}
}
