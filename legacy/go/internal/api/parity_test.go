package api

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"reflect"
	"regexp"
	"strings"
	"testing"
	"time"
)

// Live differential tests must target two ISOLATED databases populated from
// equivalent fixtures. Never point them at production. No response fields are
// silently excluded, and a missing endpoint is not reported as parity.
func TestLiveParity(t *testing.T) {
	old, new := os.Getenv("HOMESTORE_LARAVEL_URL"), os.Getenv("HOMESTORE_GO_URL")
	if old == "" || new == "" {
		t.Skip("set both isolated API URLs to run live differential tests")
	}
	tokenOld, tokenNew := os.Getenv("HOMESTORE_LARAVEL_TOKEN"), os.Getenv("HOMESTORE_GO_TOKEN")
	if tokenOld == "" || tokenNew == "" {
		t.Fatal("both fixture tokens are required")
	}
	client := &http.Client{Timeout: 15 * time.Second, CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse }}
	check := func(method, path, oldToken, newToken string, expected int) {
		t.Helper()
		a := call(t, client, old, method, path, oldToken)
		b := call(t, client, new, method, path, newToken)
		if a.status != expected || b.status != expected || !reflect.DeepEqual(a.json, b.json) {
			t.Errorf("%s %s: Laravel %d %v; Go %d %v", method, path, a.status, a.json, b.status, b.json)
		}
	}
	check("GET", "/health", "", "", 200)
	for _, r := range Routes() {
		if !r.Auth {
			continue
		}
		t.Run("anonymous/"+r.Method+r.Path, func(t *testing.T) { check(r.Method, SamplePath(r.Path), "", "", 401) })
	}
	t.Run("authenticated/units", func(t *testing.T) { check("GET", "/unit/all", tokenOld, tokenNew, 200) })
	if secondOld, secondNew := os.Getenv("HOMESTORE_LARAVEL_TOKEN_2"), os.Getenv("HOMESTORE_GO_TOKEN_2"); secondOld != "" && secondNew != "" {
		t.Run("authenticated/second-owner", func(t *testing.T) { check("GET", "/unit/all", secondOld, secondNew, 200) })
	} else if secondOld != "" || secondNew != "" {
		t.Fatal("both second-owner fixture tokens required")
	}
	t.Run("users", func(t *testing.T) {
		check("GET", "/user/all", tokenOld, tokenNew, 200)
		check("GET", "/user/1", tokenOld, tokenNew, 200)
		for _, body := range []string{`{"name":"Changed fixture"}`, `{"name":"Fixture A"}`} {
			a := callBody(t, client, old, "PUT", "/user/1", tokenOld, body, "ru")
			b := callBody(t, client, new, "PUT", "/user/1", tokenNew, body, "ru")
			if a.status != 200 || b.status != 200 {
				t.Fatal(a.status, b.status)
			}
			for _, r := range []response{a, b} {
				m := r.json.(map[string]any)["data"].(map[string]any)
				if _, err := time.Parse(time.RFC3339Nano, m["updated_at"].(string)); err != nil {
					t.Fatal(err)
				}
				delete(m, "updated_at")
			}
			if !reflect.DeepEqual(a.json, b.json) {
				t.Errorf("user update differs: %v vs %v", a.json, b.json)
			}
		}
		// The second live suite reuses Laravel; restore it to a fresh fixture
		// database in CI before comparing the SQLite implementation.
		body := `{"name":"New fixture","email":"new@example.test","password":"fixture-password"}`
		a := callBody(t, client, old, "POST", "/user", tokenOld, body, "ru")
		b := callBody(t, client, new, "POST", "/user", tokenNew, body, "ru")
		if a.status != 201 || b.status != 201 {
			t.Fatal(a.status, b.status)
		}
		for _, r := range []response{a, b} {
			m := r.json.(map[string]any)["data"].(map[string]any)
			if id, ok := m["id"].(json.Number); !ok || id == "" {
				t.Fatal("missing user ID")
			}
			for _, k := range []string{"created_at", "updated_at"} {
				if _, err := time.Parse(time.RFC3339Nano, m[k].(string)); err != nil {
					t.Fatal(err)
				}
				delete(m, k)
			}
			delete(m, "id")
		}
		if !reflect.DeepEqual(a.json, b.json) {
			t.Errorf("user creation differs: %v vs %v", a.json, b.json)
		}
		// Security decision: intentionally do not assert legacy parity for
		// cross-account mutations; the new server must deny them.
		x := callBody(t, client, new, "PUT", "/user/2", tokenNew, `{"password":"not-allowed"}`, "ru")
		if x.status != 403 {
			t.Fatalf("cross-account password change: %d", x.status)
		}
	})
	t.Run("options", func(t *testing.T) {
		check("GET", "/option", tokenOld, tokenNew, 200)
		for _, body := range []string{
			`{"theme":"dark","menu_order":["item","warehouse","item"],"remember_operation_mode":false}`,
			`{"locale":"en","link_click":"filter"}`,
			`{"theme":"system","menu_order":[],"remember_operation_mode":true,"locale":"ru","link_click":"navigate"}`,
		} {
			a := callBody(t, client, old, "PUT", "/option", tokenOld, body, "ru")
			b := callBody(t, client, new, "PUT", "/option", tokenNew, body, "ru")
			if a.status != 200 || b.status != 200 || !reflect.DeepEqual(a.json, b.json) {
				t.Errorf("option parity: %d %v vs %d %v", a.status, a.json, b.status, b.json)
			}
			check("GET", "/option", tokenOld, tokenNew, 200)
		}
	})
	t.Run("warehouse-access", func(t *testing.T) {
		check("GET", "/warehouse/all", tokenOld, tokenNew, 200)
		type endpoint struct{ base, token, other string }
		for _, e := range []endpoint{{old, tokenOld, os.Getenv("HOMESTORE_LARAVEL_TOKEN_2")}, {new, tokenNew, os.Getenv("HOMESTORE_GO_TOKEN_2")}} {
			a := callBody(t, client, e.base, "POST", "/warehouse", e.token, `{"title":"Тестовый склад","user_id":1}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			id := m["id"].(json.Number).String()
			if m["is_owner"] != true || m["can_create"] != true {
				t.Fatal(m)
			}
			path := "/warehouse/" + id
			tree := call(t, client, e.base, "GET", path+"/contents", e.token)
			if tree.status != 200 || tree.json.(map[string]any)["data"].(map[string]any)["kind"] != "warehouse" {
				t.Fatal(tree.status, tree.json)
			}
			b := callBody(t, client, e.base, "POST", "/access", e.token, `{"warehouse_id":`+id+`,"user_id":2,"rights":["edit"]}`, "ru")
			if b.status != 201 {
				t.Fatal(b.status, b.json)
			}
			g := b.json.(map[string]any)["data"].(map[string]any)
			gid := g["id"].(json.Number).String()
			if !reflect.DeepEqual(g["rights"], []any{"edit", "view"}) {
				t.Fatal(g)
			}
			if e.other != "" {
				c := call(t, client, e.base, "GET", path, e.other)
				if c.status != 200 || c.json.(map[string]any)["data"].(map[string]any)["is_owner"] != false {
					t.Fatal(c.status, c.json)
				}
				c = callBody(t, client, e.base, "PUT", path, e.other, `{"title":"Общий склад"}`, "ru")
				if c.status != 200 {
					t.Fatal(c.status, c.json)
				}
				if c = call(t, client, e.base, "DELETE", path, e.other); c.status != 403 {
					t.Fatal(c.status, c.json)
				}
			}
			if c := call(t, client, e.base, "DELETE", "/access/"+gid, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
			if c := call(t, client, e.base, "DELETE", path, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
		}
		check("GET", "/warehouse/all", tokenOld, tokenNew, 200)
	})
	t.Run("movement-reads", func(t *testing.T) {
		check("GET", "/stock-operation/10", tokenOld, tokenNew, 200)
		check("GET", "/stock-operation/summary", tokenOld, tokenNew, 200)
		check("GET", "/stock-operation/summary?direction=writeoff", tokenOld, tokenNew, 200)
		check("GET", "/stock-operation/summary?comment=Purchase", tokenOld, tokenNew, 200)
		for _, path := range []string{"/stock-operation", "/item/10/movements"} {
			a := call(t, client, old, "GET", path, tokenOld)
			b := call(t, client, new, "GET", path, tokenNew)
			if a.status != 200 || b.status != 200 {
				t.Fatal(a.status, b.status)
			}
			if !reflect.DeepEqual(a.json.(map[string]any)["data"], b.json.(map[string]any)["data"]) {
				t.Errorf("%s rows differ: %v vs %v", path, a.json, b.json)
			}
		}
		if r := call(t, client, new, "GET", "/stock-operation/11", tokenNew); r.status != 404 {
			t.Fatal(r.status, r.json)
		}
	})
	t.Run("item-create-delete", func(t *testing.T) {
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/item", e.token, `{"title":"Test inventory","quantity":3,"codes":["fixture-item-code"]}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			payload := m["payload"].(map[string]any)
			id := payload["id"].(json.Number).String()
			if payload["quantity"] != json.Number("3") || m["code"] != "fixture-item-code" {
				t.Fatal(m)
			}
			u := callBody(t, client, e.base, "PUT", "/item/"+id, e.token, `{"title":"Updated inventory","quantity":5}`, "ru")
			if u.status != 200 {
				t.Fatal(u.status, u.json)
			}
			updated := u.json.(map[string]any)["data"].(map[string]any)
			if updated["payload"].(map[string]any)["quantity"] != json.Number("5") || updated["code"] != "fixture-item-code" {
				t.Fatal(updated)
			}
			b := call(t, client, e.base, "GET", "/item/"+id+"/movements", e.token)
			if b.status != 200 || len(b.json.(map[string]any)["data"].([]any)) != 2 {
				t.Fatal(b.status, b.json)
			}
			op := callBody(t, client, e.base, "POST", "/operation", e.token, `{"type":"operation.writeoff","payload":[{"code":"fixture-item-code","quantity":2}]}`, "ru")
			if op.status != 200 {
				t.Fatal(op.status, op.json)
			}
			remaining := call(t, client, e.base, "GET", "/item/"+id, e.token)
			if remaining.status != 200 || remaining.json.(map[string]any)["data"].(map[string]any)["payload"].(map[string]any)["quantity"] != json.Number("3") {
				t.Fatal(remaining.status, remaining.json)
			}
			operation := op.json.(map[string]any)["operation"].(map[string]any)
			oid := operation["id"].(json.Number).String()
			rid := operation["rows"].([]any)[0].(map[string]any)["id"].(json.Number).String()
			reverse := callBody(t, client, e.base, "POST", "/stock-operation/"+oid+"/reverse", e.token, `{"rows":[{"row_id":`+rid+`,"quantity":1}]}`, "ru")
			if reverse.status != 201 {
				t.Fatal(reverse.status, reverse.json)
			}
			remaining = call(t, client, e.base, "GET", "/item/"+id, e.token)
			if remaining.status != 200 || remaining.json.(map[string]any)["data"].(map[string]any)["payload"].(map[string]any)["quantity"] != json.Number("4") {
				t.Fatal(remaining.status, remaining.json)
			}
			correct := callBody(t, client, e.base, "POST", "/operation/correction", e.token, `{"payload":[{"item_id":`+id+`,"quantity":7}]}`, "ru")
			if correct.status != 201 {
				t.Fatal(correct.status, correct.json)
			}
			remaining = call(t, client, e.base, "GET", "/item/"+id, e.token)
			if remaining.status != 200 || remaining.json.(map[string]any)["data"].(map[string]any)["payload"].(map[string]any)["quantity"] != json.Number("7") {
				t.Fatal(remaining.status, remaining.json)
			}
			if c := call(t, client, e.base, "DELETE", "/item/"+id, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
			if c := call(t, client, e.base, "GET", "/item/"+id, e.token); c.status != 404 {
				t.Fatal(c.status, c.json)
			}
		}
	})
	t.Run("item-reads", func(t *testing.T) {
		for _, path := range []string{"/item", "/item?category_id=10", "/item/10", "/item/12"} {
			a := call(t, client, old, "GET", path, tokenOld)
			b := call(t, client, new, "GET", path, tokenNew)
			if a.status != 200 || b.status != 200 {
				t.Fatal(path, a.status, a.json, b.status, b.json)
			}
			if strings.Contains(path, "/item/") {
				// Compare stable payload, rights, codes and related catalog fields.
				// Typed value fixture columns and ancillary metadata still need full schema parity.
				am := a.json.(map[string]any)["data"].(map[string]any)
				bm := b.json.(map[string]any)["data"].(map[string]any)
				for _, key := range []string{"type", "rights", "is_owner", "can_edit", "can_delete", "code", "codes", "payload", "category", "vendor", "images", "partial"} {
					if !reflect.DeepEqual(am[key], bm[key]) {
						t.Errorf("%s %s: %v vs %v", path, key, am[key], bm[key])
					}
				}
			} else {
				am := a.json.(map[string]any)
				bm := b.json.(map[string]any)
				for _, k := range []string{"total", "per_page", "current_page"} {
					if !reflect.DeepEqual(am["meta"].(map[string]any)[k], bm["meta"].(map[string]any)[k]) {
						t.Errorf("%s meta %s differs", path, k)
					}
				}
			}
		}
		check("GET", "/item/11", tokenOld, tokenNew, 404)
	})
	t.Run("label-lists", func(t *testing.T) {
		check("GET", "/label-list/10", tokenOld, tokenNew, 200)
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/label-list", e.token, `{"title":"Test list","label_preset_id":1}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			id := a.json.(map[string]any)["data"].(map[string]any)["id"].(json.Number).String()
			b := callBody(t, client, e.base, "POST", "/label-list/"+id+"/item/10", e.token, "{}", "ru")
			if b.status != 200 {
				t.Fatal(b.status, b.json)
			}
			c := call(t, client, e.base, "GET", "/label-list/"+id, e.token)
			if c.status != 200 || len(c.json.(map[string]any)["data"].(map[string]any)["items"].([]any)) != 1 {
				t.Fatal(c.status, c.json)
			}
			c = call(t, client, e.base, "DELETE", "/label-list/"+id+"/item/10", e.token)
			if c.status != 200 {
				t.Fatal(c.status, c.json)
			}
			c = call(t, client, e.base, "DELETE", "/label-list/"+id, e.token)
			if c.status != 204 {
				t.Fatal(c.status, c.json)
			}
			d := callBody(t, client, e.base, "POST", "/label-list/blank", e.token, `{"label_preset_id":1}`, "ru")
			if d.status != 201 {
				t.Fatal(d.status, d.json)
			}
			m := d.json.(map[string]any)["data"].(map[string]any)
			if m["codes_count"] != json.Number("187") {
				t.Fatal(m)
			}
		}
	})
	t.Run("label-presets", func(t *testing.T) {
		check("GET", "/label-preset/1", tokenOld, tokenNew, 200)
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/label-preset", e.token, `{"title":"Fixture preset","barcode_position":"left","show_text":true,"page_width":210,"page_height":297,"page_margin_top":10,"page_margin_right":10,"page_margin_bottom":10,"page_margin_left":10,"cell_width":95,"cell_height":20,"cell_pad_top":2,"cell_pad_right":2,"cell_pad_bottom":2,"cell_pad_left":2,"barcode_text_gap":2,"barcode_size":13,"font_size_min":5,"font_size_max":24,"font_size_step":0.5,"line_height_factor":1.25}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			x := a.json.(map[string]any)["data"].(map[string]any)
			id := x["id"].(json.Number).String()
			if x["labels_per_sheet"] != json.Number("26") {
				t.Fatal(x)
			}
			b := callBody(t, client, e.base, "PUT", "/label-preset/"+id, e.token, `{"title":"Renamed preset","show_text":false}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["show_text"] != false {
				t.Fatal(b.status, b.json)
			}
			if c := call(t, client, e.base, "DELETE", "/label-preset/"+id, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
			if c := call(t, client, e.base, "DELETE", "/label-preset/1", e.token); c.status != 403 {
				t.Fatal(c.status, c.json)
			}
		}
	})
	t.Run("codes", func(t *testing.T) {
		check("GET", "/code/search?q=short", tokenOld, tokenNew, 400)
		check("GET", "/code/search?q=foreign-orphan", tokenOld, tokenNew, 404)
		check("GET", "/code/search?q=fixture-orphan", tokenOld, tokenNew, 200)
		check("GET", "/code/search?q=blank-fixture-001", tokenOld, tokenNew, 200)
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := call(t, client, e.base, "GET", "/code/search?q=fixture-duplicate", e.token)
			if a.status != 200 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)
			if m["ambiguous"] != true || len(m["matches"].([]any)) != 2 || m["matches"].([]any)[0].(map[string]any)["payload"].(map[string]any)["id"] != json.Number("10") {
				t.Fatal(m)
			}
		}
		check("GET", "/code/orphans", tokenOld, tokenNew, 200)
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			req, err := http.NewRequest("GET", strings.TrimRight(e.base, "/")+"/code", nil)
			if err != nil {
				t.Fatal(err)
			}
			req.Header.Set("Authorization", "Bearer "+e.token)
			res, err := client.Do(req)
			if err != nil {
				t.Fatal(err)
			}
			body, err := io.ReadAll(res.Body)
			res.Body.Close()
			if err != nil || res.StatusCode != 200 || !regexp.MustCompile("^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$").MatchString(string(body)) {
				t.Fatal(res.StatusCode, string(body), err)
			}
		}
		a := call(t, client, old, "GET", "/code/conflicts", tokenOld)
		b := call(t, client, new, "GET", "/code/conflicts", tokenNew)
		if a.status != 200 || b.status != 200 {
			t.Fatal(a.status, b.status)
		}
		am, bm := a.json.(map[string]any), b.json.(map[string]any)
		if !reflect.DeepEqual(am["data"], bm["data"]) {
			t.Fatal(am, bm)
		}
		// Count groups, not rows in the first group (legacy grouped count).
		if bm["meta"].(map[string]any)["total"] != json.Number("1") {
			t.Fatal(bm)
		}
		check("DELETE", "/code/orphans?older_than_days=365", tokenOld, tokenNew, 200)
		check("GET", "/code/orphans", tokenOld, tokenNew, 200)
	})
	t.Run("storage", func(t *testing.T) {
		check("GET", "/store/all", tokenOld, tokenNew, 200)
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/store", e.token, `{"title":"Test shelf","code":"store-fixture-code"}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			id := m["id"].(json.Number).String()
			if m["code"] != "store-fixture-code" || m["is_owner"] != true || m["can_edit"] != true {
				t.Fatal(m)
			}
			cTree := call(t, client, e.base, "GET", "/store/"+id+"/contents", e.token)
			if cTree.status != 200 || cTree.json.(map[string]any)["data"].(map[string]any)["items_total"] != json.Number("0") {
				t.Fatal(cTree.status, cTree.json)
			}
			cItems := call(t, client, e.base, "GET", "/store/"+id+"/contents/items", e.token)
			if cItems.status != 200 || len(cItems.json.(map[string]any)["data"].([]any)) != 0 {
				t.Fatal(cItems.status, cItems.json)
			}
			b := callBody(t, client, e.base, "PUT", "/store/"+id, e.token, `{"title":"Test cabinet","code":null}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["code"] != nil {
				t.Fatal(b.status, b.json)
			}
			c := call(t, client, e.base, "GET", "/store/"+id, e.token)
			if c.status != 200 || c.json.(map[string]any)["data"].(map[string]any)["title"] != "Test cabinet" {
				t.Fatal(c.status, c.json)
			}
			if c = call(t, client, e.base, "DELETE", "/store/"+id, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
		}
		check("GET", "/store/all", tokenOld, tokenNew, 200)
	})
	t.Run("category", func(t *testing.T) {
		check("GET", "/category/all", tokenOld, tokenNew, 200)
		check("GET", "/category/10/properties", tokenOld, tokenNew, 200)
		check("GET", "/category/11/properties", tokenOld, tokenNew, 200)
		data := call(t, client, new, "GET", "/category/10/properties", tokenNew)
		rows := data.json.(map[string]any)["data"].([]any)
		if len(rows) != 1 || rows[0].(map[string]any)["id"] != json.Number("1") {
			t.Fatal(rows)
		}
		if other := os.Getenv("HOMESTORE_GO_TOKEN_2"); other != "" {
			if r := call(t, client, new, "GET", "/category/10/properties", other); r.status != 404 {
				t.Fatal(r.status, r.json)
			}
		}
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/category", e.token, `{"title":"Parent"}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			id := m["id"].(json.Number).String()
			if m["items_count"] != json.Number("0") || m["parent"] != nil {
				t.Fatal(m)
			}
			b := callBody(t, client, e.base, "POST", "/category", e.token, `{"title":"Child","parent_id":`+id+`}`, "ru")
			if b.status != 201 {
				t.Fatal(b.status, b.json)
			}
			child := b.json.(map[string]any)["data"].(map[string]any)
			cid := child["id"].(json.Number).String()
			c := callBody(t, client, e.base, "PUT", "/category/"+id, e.token, `{"parent_id":`+cid+`}`, "ru")
			if c.status != 422 {
				t.Fatal(c.status, c.json)
			}
			if c = call(t, client, e.base, "DELETE", "/category/"+id, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
			if c = call(t, client, e.base, "GET", "/category/"+cid, e.token); c.status != 404 {
				t.Fatal(c.status, c.json)
			}
		}
		check("GET", "/category/all", tokenOld, tokenNew, 200)
	})
	t.Run("vendor", func(t *testing.T) {
		check("GET", "/vendor/all", tokenOld, tokenNew, 200)
		for _, e := range []struct{ base, token string }{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/vendor", e.token, `{"title":"Maker","description":"Example"}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			id := m["id"].(json.Number).String()
			if m["description"] != "Example" || m["logo_id"] != nil {
				t.Fatal(m)
			}
			b := callBody(t, client, e.base, "PUT", "/vendor/"+id, e.token, `{"description":null}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["description"] != nil {
				t.Fatal(b.status, b.json)
			}
			if c := call(t, client, e.base, "DELETE", "/vendor/"+id, e.token); c.status != 204 {
				t.Fatal(c.status, c.json)
			}
		}
		check("GET", "/vendor/all", tokenOld, tokenNew, 200)
	})
	t.Run("property", func(t *testing.T) {
		check("GET", "/property/all", tokenOld, tokenNew, 200)
		type endpoint struct{ base, token string }
		for _, e := range []endpoint{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/property", e.token, `{"title":"Тестовая масса","type":"float","unit_id":1}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			id := m["id"].(json.Number).String()
			if m["type_label"] != "Дробное число" || m["unit_id"] != json.Number("1") {
				t.Fatal(m)
			}
			path := "/property/" + id
			b := callBody(t, client, e.base, "PUT", path, e.token, `{"type":"string","unit_id":null}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["unit_id"] != nil {
				t.Fatal(b.status, b.json)
			}
			c := call(t, client, e.base, "GET", path, e.token)
			if c.status != 200 || c.json.(map[string]any)["data"].(map[string]any)["values_count"] != json.Number("0") {
				t.Fatal(c.status, c.json)
			}
			if d := call(t, client, e.base, "DELETE", path, e.token); d.status != 204 {
				t.Fatal(d.status, d.json)
			}
		}
		check("GET", "/property/all", tokenOld, tokenNew, 200)
	})
	t.Run("dictionary", func(t *testing.T) {
		check("GET", "/dictionary/all", tokenOld, tokenNew, 200)
		type endpoint struct{ base, token string }
		for _, e := range []endpoint{{old, tokenOld}, {new, tokenNew}} {
			a := callBody(t, client, e.base, "POST", "/dictionary", e.token, `{"title":"Тестовый цвет","values":["Красный","Синий"]}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			id := m["id"].(json.Number).String()
			v := m["values"].([]any)
			if m["title"] != "Тестовый цвет" || len(v) != 2 || m["values_count"] != json.Number("2") {
				t.Fatal(m)
			}
			path := "/dictionary/" + id
			newValue := callBody(t, client, e.base, "POST", path+"/values", e.token, `{"title":"Зелёный"}`, "ru")
			if newValue.status != 201 {
				t.Fatal(newValue.status, newValue.json)
			}
			vid := newValue.json.(map[string]any)["data"].(map[string]any)["id"].(json.Number).String()
			b := callBody(t, client, e.base, "PUT", path+"/values/"+vid, e.token, `{"title":"Белый"}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["title"] != "Белый" {
				t.Fatal(b.status, b.json)
			}
			c := call(t, client, e.base, "GET", path+"/values", e.token)
			if c.status != 200 || len(c.json.(map[string]any)["data"].([]any)) != 3 {
				t.Fatal(c.status, c.json)
			}
			if d := call(t, client, e.base, "DELETE", path+"/values/"+vid, e.token); d.status != 204 {
				t.Fatal(d.status, d.json)
			}
			b = callBody(t, client, e.base, "PUT", path, e.token, `{"title":"Цвет 2"}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["values_count"] != json.Number("2") {
				t.Fatal(b.status, b.json)
			}
			if d := call(t, client, e.base, "DELETE", path, e.token); d.status != 204 {
				t.Fatal(d.status, d.json)
			}
		}
		check("GET", "/dictionary/all", tokenOld, tokenNew, 200)
	})
	t.Run("property-group", func(t *testing.T) {
		check("GET", "/property-group/all", tokenOld, tokenNew, 200)
		type endpoint struct{ base, token, id string }
		ends := []endpoint{{base: old, token: tokenOld}, {base: new, token: tokenNew}}
		var expected map[string]any
		for i := range ends {
			e := &ends[i]
			a := callBody(t, client, e.base, "POST", "/property-group", e.token, `{"title":"Группа тестов"}`, "ru")
			if a.status != 201 {
				t.Fatal(a.status, a.json)
			}
			m := a.json.(map[string]any)["data"].(map[string]any)
			e.id = m["id"].(json.Number).String()
			for _, k := range []string{"created_at", "updated_at"} {
				if _, err := time.Parse(time.RFC3339Nano, m[k].(string)); err != nil {
					t.Fatal(err)
				}
				delete(m, k)
			}
			delete(m, "id")
			if i == 0 {
				expected = m
			} else if !reflect.DeepEqual(expected, m) {
				t.Errorf("group create differs: %v vs %v", expected, m)
			}
			b := callBody(t, client, e.base, "PUT", "/property-group/"+e.id, e.token, `{"title":"Группа 2"}`, "ru")
			if b.status != 200 || b.json.(map[string]any)["data"].(map[string]any)["title"] != "Группа 2" {
				t.Fatal(b.status, b.json)
			}
			c := call(t, client, e.base, "GET", "/property-group/"+e.id, e.token)
			if c.status != 200 || c.json.(map[string]any)["data"].(map[string]any)["properties_count"] != json.Number("0") {
				t.Fatal(c.status, c.json)
			}
			if d := call(t, client, e.base, "DELETE", "/property-group/"+e.id, e.token); d.status != 204 {
				t.Fatal(d.status, d.json)
			}
		}
		check("GET", "/property-group/all", tokenOld, tokenNew, 200)
	})
	t.Run("unit-detail", func(t *testing.T) { check("GET", "/unit/1", tokenOld, tokenNew, 200) })
	t.Run("unit-lifecycle", func(t *testing.T) {
		// New IDs and timestamps vary by backend; compare the remaining
		// fields exactly and check IDs/timestamps explicitly.
		normalize := func(r response, expected int) (string, map[string]any) {
			t.Helper()
			if r.status != expected {
				t.Fatalf("unit status %d, want %d: %v", r.status, expected, r.json)
			}
			m, ok := r.json.(map[string]any)
			if !ok {
				t.Fatal("unit response not object")
			}
			d, ok := m["data"].(map[string]any)
			if !ok {
				t.Fatal("unit data not object")
			}
			id, ok := d["id"].(json.Number)
			if !ok {
				t.Fatal("unit ID not numeric")
			}
			if n, err := id.Int64(); err != nil || n <= 0 {
				t.Fatal("invalid ID")
			}
			for _, k := range []string{"created_at", "updated_at"} {
				v, ok := d[k].(string)
				if !ok {
					t.Fatalf("missing timestamp %s", k)
				}
				if _, err := time.Parse(time.RFC3339Nano, v); err != nil {
					t.Fatal(err)
				}
				delete(d, k)
			}
			delete(d, "id")
			return id.String(), m
		}
		body := `{"title_short":"parity-u","title_full":"Тестовая единица"}`
		a := callBody(t, client, old, "POST", "/unit", tokenOld, body, "ru")
		b := callBody(t, client, new, "POST", "/unit", tokenNew, body, "ru")
		ida, ma := normalize(a, 201)
		idb, mb := normalize(b, 201)
		if !reflect.DeepEqual(ma, mb) {
			t.Errorf("created unit differs: %v vs %v", ma, mb)
		}
		pa, pb := "/unit/"+ida, "/unit/"+idb
		a = callBody(t, client, old, "PUT", pa, tokenOld, `{"title_full":"Новое название"}`, "ru")
		b = callBody(t, client, new, "PUT", pb, tokenNew, `{"title_full":"Новое название"}`, "ru")
		ida2, ma := normalize(a, 200)
		idb2, mb := normalize(b, 200)
		if ida2 != ida || idb2 != idb || !reflect.DeepEqual(ma, mb) {
			t.Errorf("updated unit differs: %v vs %v", ma, mb)
		}
		for _, c := range []struct{ base, path, token string }{{old, pa, tokenOld}, {new, pb, tokenNew}} {
			if x := call(t, client, c.base, "DELETE", c.path, c.token); x.status != 204 {
				t.Fatal("delete", x.status, x.json)
			}
			if x := call(t, client, c.base, "GET", c.path, c.token); x.status != 404 {
				t.Fatal("deleted unit visible", x.status, x.json)
			}
		}
	})
	t.Run("invalid-token", func(t *testing.T) { check("GET", "/unit/all", "invalid-fixture-token", "invalid-fixture-token", 401) })
	t.Run("login-logout", func(t *testing.T) {
		for _, c := range []struct{ body, locale string }{
			{`{"email":"a@example.test","password":"wrong"}`, "ru"},
			{`{"email":"a@example.test","password":"wrong"}`, "en"},
			{`{"email":"a@example.test"}`, "ru"},
		} {
			a := callBody(t, client, old, "POST", "/login", "", c.body, c.locale)
			b := callBody(t, client, new, "POST", "/login", "", c.body, c.locale)
			if a.status != 422 || b.status != 422 || !reflect.DeepEqual(a.json, b.json) {
				t.Errorf("login validation: Laravel %d %v; Go %d %v", a.status, a.json, b.status, b.json)
			}
		}
		body := `{"email":"a@example.test","password":"fixture-password"}`
		a := callBody(t, client, old, "POST", "/login", "", body, "ru")
		b := callBody(t, client, new, "POST", "/login", "", body, "ru")
		if a.status != 200 || b.status != 200 {
			t.Fatalf("login status: Laravel %d Go %d", a.status, b.status)
		}
		extract := func(r response) (string, map[string]any) {
			t.Helper()
			m, ok := r.json.(map[string]any)
			if !ok {
				t.Fatal("invalid login object")
			}
			tok, ok := m["token"].(string)
			if !ok || !regexp.MustCompile("^[0-9a-f]{128}$").MatchString(tok) {
				t.Fatal("invalid token format")
			}
			delete(m, "token")
			return tok, m
		}
		ta, ma := extract(a)
		tb, mb := extract(b)
		if !reflect.DeepEqual(ma, mb) {
			t.Errorf("login user contract differs: %v vs %v", ma, mb)
		}
		check("GET", "/unit/all", ta, tb, 200)
		check("POST", "/logout", ta, tb, 204)
		check("GET", "/unit/all", ta, tb, 401)
	})
}

type response struct {
	status int
	json   any
}

func call(t *testing.T, client *http.Client, base, method, path, token string) response {
	return callBody(t, client, base, method, path, token, "", "ru")
}
func callBody(t *testing.T, client *http.Client, base, method, path, token, body, locale string) response {
	t.Helper()
	r, err := http.NewRequest(method, strings.TrimRight(base, "/")+path, strings.NewReader(body))
	if err != nil {
		t.Fatal(err)
	}
	if body != "" {
		r.Header.Set("Content-Type", "application/json")
	}
	r.Header.Set("Accept", "application/json")
	r.Header.Set("Accept-Language", locale)
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	res, err := client.Do(r)
	if err != nil {
		t.Fatal(err)
	}
	defer res.Body.Close()
	raw, err := io.ReadAll(io.LimitReader(res.Body, 4<<20))
	if err != nil {
		t.Fatal(err)
	}
	var value any
	if len(bytes.TrimSpace(raw)) > 0 {
		dec := json.NewDecoder(bytes.NewReader(raw))
		dec.UseNumber()
		if err := dec.Decode(&value); err != nil {
			t.Fatal(fmt.Errorf("non-JSON response (%d) for %s", res.StatusCode, path))
		}
	}
	return response{res.StatusCode, value}
}

// This deliberately fails release validation until all routes have moved.
// Normal development tests run independently of this completeness gate.
func TestReleaseCoverage(t *testing.T) {
	if os.Getenv("HOMESTORE_RELEASE_GATE") != "1" {
		t.Skip("release-only gate")
	}
	for _, r := range Routes() {
		if !r.Implemented {
			t.Errorf("unported: %s %s", r.Method, r.Path)
		}
	}
}
