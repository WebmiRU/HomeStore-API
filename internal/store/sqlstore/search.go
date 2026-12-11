package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"slices"
	"sort"
	"strings"
	"unicode"
)

var _ store.SearchRepository = (*DB)(nil)

type searchHit struct {
	kind      string
	id        int64
	rank, sim float64
}

func searchWords(s string) []string {
	return strings.FieldsFunc(strings.ToLower(s), func(r rune) bool { return !unicode.IsLetter(r) && !unicode.IsNumber(r) })
}
func searchLiteral(title, q string, words []string) (float64, float64) {
	title = strings.ToLower(title)
	if title == strings.ToLower(q) {
		return 1, 1
	}
	matched := 0
	for _, w := range words {
		if strings.Contains(title, w) {
			matched++
		}
	}
	if matched == 0 {
		return 0, 0
	}
	return float64(matched) / float64(len(words)), 0
}

// Use installed legacy PostgreSQL dictionaries and vectors when present.
// Lightweight test/portable schemas can still use Unicode literal matching.
func (d *DB) searchMorphology(ctx context.Context) (bool, error) {
	if d.dialect != store.Postgres {
		return false, nil
	}
	var enabled bool
	err := d.SQL.QueryRowContext(ctx, "SELECT EXISTS (SELECT 1 FROM pg_catalog.pg_ts_config WHERE cfgname='russian_hunspell' AND cfgnamespace='public'::regnamespace) AND EXISTS (SELECT 1 FROM pg_catalog.pg_ts_dict WHERE dictname='russian_hunspell' AND dictnamespace='public'::regnamespace) AND to_regprocedure('public.morph_tsquery(text)') IS NOT NULL AND to_regprocedure('similarity(text,text)') IS NOT NULL AND to_regprocedure('word_similarity(text,text)') IS NOT NULL AND (SELECT count(*) FROM pg_attribute WHERE attrelid IN (to_regclass('item'),to_regclass('store')) AND attname IN ('search_vector','morph_vector') AND NOT attisdropped)=4").Scan(&enabled)
	return enabled, err
}
func (d *DB) Search(ctx context.Context, actor int64, q string) ([]store.SearchResult, error) {
	out := []store.SearchResult{}
	q = strings.TrimSpace(q)
	words := searchWords(q)
	if len(words) == 0 {
		return out, nil
	}
	advanced, err := d.searchMorphology(ctx)
	if err != nil {
		return nil, err
	}
	hits := []searchHit{}
	for _, kind := range []string{"item", "store"} {
		visible := d.visibleItem("x", 1)
		if kind == "store" {
			visible = d.visibleStore("x", 1)
		}
		if advanced {
			parts := []string{}
			for _, w := range words {
				if len([]rune(w)) >= 5 {
					w += ":*"
				}
				parts = append(parts, w)
			}
			stmt := "WITH query AS (SELECT to_tsquery('russian_hunspell',$2) AS ts,public.morph_tsquery($3) AS morph,(SELECT bool_and(ts_lexize('russian_hunspell',w) IS NOT NULL) FROM unnest($4::text[]) w) AS recognized) SELECT x.id,GREATEST(ts_rank(x.search_vector,query.ts),ts_rank(x.morph_vector,query.morph)),similarity(x.title,$3) FROM " + kind + " x CROSS JOIN query WHERE x.deleted_at IS NULL AND " + visible + " AND (x.search_vector @@ query.ts OR x.morph_vector @@ query.morph OR (char_length($3)>=6 AND similarity(x.title,$3)>0.15 AND ((query.recognized AND strpos(lower(x.title),lower(left($3,5)))>0) OR (NOT query.recognized AND word_similarity($3,x.title)>0.4))) OR EXISTS(SELECT 1 FROM unnest($4::text[]) w WHERE strpos(lower(x.title),w)>0))"
			rows, e := d.SQL.QueryContext(ctx, stmt, actor, strings.Join(parts, " | "), q, words)
			if e != nil {
				return nil, e
			}
			for rows.Next() {
				h := searchHit{kind: kind}
				if e = rows.Scan(&h.id, &h.rank, &h.sim); e != nil {
					rows.Close()
					return nil, e
				}
				hits = append(hits, h)
			}
			e = rows.Err()
			rows.Close()
			if e != nil {
				return nil, e
			}
		} else {
			rows, e := d.SQL.QueryContext(ctx, "SELECT x.id,x.title FROM "+kind+" x WHERE x.deleted_at IS NULL AND "+visible, actor)
			if e != nil {
				return nil, e
			}
			for rows.Next() {
				h := searchHit{kind: kind}
				var title string
				if e = rows.Scan(&h.id, &title); e != nil {
					rows.Close()
					return nil, e
				}
				h.rank, h.sim = searchLiteral(title, q, words)
				if h.rank > 0 {
					hits = append(hits, h)
				}
			}
			e = rows.Err()
			rows.Close()
			if e != nil {
				return nil, e
			}
		}
	}
	sort.SliceStable(hits, func(i, j int) bool {
		a, b := hits[i], hits[j]
		if a.rank != b.rank {
			return a.rank > b.rank
		}
		if a.sim != b.sim {
			return a.sim > b.sim
		}
		if a.kind != b.kind {
			return a.kind < b.kind
		}
		return a.id < b.id
	})
	for _, h := range hits {
		var title string
		var titlePrint, code *string
		var owner, location *int64
		var created, updated *string
		var rights []string
		var images []store.Image
		if h.kind == "item" {
			x, e := d.item(ctx, d.SQL, actor, h.id)
			if errors.Is(e, store.ErrNotFound) {
				continue
			}
			if e != nil {
				return nil, e
			}
			title, titlePrint, owner, location, created, updated = x.Title, x.TitlePrint, x.OwnerID, x.StoreID, x.CreatedAt, x.UpdatedAt
			rights, e = d.itemRights(ctx, d.SQL, actor, x)
			if e != nil {
				return nil, e
			}
		} else {
			x, e := d.storage(ctx, d.SQL, actor, h.id, false)
			if errors.Is(e, store.ErrNotFound) {
				continue
			}
			if e != nil {
				return nil, e
			}
			title, titlePrint, owner, location, created, updated = x.Title, x.TitlePrint, x.UserID, x.ParentID, x.CreatedAt, x.UpdatedAt
			rights, e = d.storageRights(ctx, d.SQL, actor, x)
			if e != nil {
				return nil, e
			}
		}
		images, err = d.imagesFor(ctx, d.SQL, h.kind, h.id)
		if err != nil {
			return nil, err
		}
		var c sql.NullString
		err = d.SQL.QueryRowContext(ctx, "SELECT code FROM code WHERE "+h.kind+"_id="+d.Placeholder(1)+" ORDER BY sort,id LIMIT 1", h.id).Scan(&c)
		if err != nil && !errors.Is(err, sql.ErrNoRows) {
			return nil, err
		}
		code = stringPtr(c)
		payload := map[string]any{"id": h.id, "title": title, "title_print": titlePrint, "created_at": dbTimestamp(created), "updated_at": dbTimestamp(updated), "code": code, "rights": rights, "is_owner": owner != nil && *owner == actor, "can_edit": slices.Contains(rights, "edit"), "can_delete": slices.Contains(rights, "delete"), "images": images}
		if h.kind == "item" {
			payload["store_id"] = location
		} else {
			payload["parent_id"] = location
		}
		out = append(out, store.SearchResult{Type: h.kind, Rank: h.rank, Sim: h.sim, Payload: payload})
	}
	return out, nil
}
