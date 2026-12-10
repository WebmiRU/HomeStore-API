package systemadmin

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/api"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
)

func testInstance(t *testing.T) (*appconfig.File, *sqlstore.DB) {
	t.Helper()
	ctx := context.Background()
	f, e := appconfig.Open(filepath.Join(t.TempDir(), "config.json"))
	if e != nil {
		t.Fatal(e)
	}
	c := f.Get()
	dsn, e := c.DSN(f.Base())
	if e != nil {
		t.Fatal(e)
	}
	db, e := sqlstore.Open(ctx, store.SQLite, dsn)
	if e != nil {
		t.Fatal(e)
	}
	t.Cleanup(func() { db.Close() })
	if e = db.MigrateSQLite(ctx); e != nil {
		t.Fatal(e)
	}
	return f, db
}
func call(t *testing.T, h http.Handler, method, path, body, token string, want int) *httptest.ResponseRecorder {
	t.Helper()
	r := httptest.NewRequest(method, "http://127.0.0.1:8081"+path, strings.NewReader(body))
	r.RemoteAddr = "127.0.0.1:12345"
	r.Header.Set("Content-Type", "application/json")
	if token != "" {
		r.Header.Set("Authorization", "Bearer "+token)
	}
	w := httptest.NewRecorder()
	h.ServeHTTP(w, r)
	if w.Code != want {
		t.Fatalf("%s %s: got %d want %d: %s", method, path, w.Code, want, w.Body.String())
	}
	return w
}
func TestLocalModeAndMultiUserTransition(t *testing.T) {
	f, db := testInstance(t)
	ctx := context.Background()
	if e := Initialize(ctx, f, db); e != nil {
		t.Fatal(e)
	}
	id := f.Get().AdminUserID
	if id <= 0 {
		t.Fatal("missing local user")
	}
	if e := Initialize(ctx, f, db); e != nil {
		t.Fatal(e)
	}
	var n int
	if e := db.SQL.QueryRow("SELECT count(*) FROM \"user\"").Scan(&n); e != nil || n != 1 {
		t.Fatal(n, e)
	}
	u, e := db.User(ctx, id)
	if e != nil || u.Name != "Пользователь" {
		t.Fatal(u, e)
	}
	ready, e := db.UserHasPassword(ctx, id)
	if e != nil || ready {
		t.Fatal("seed must not have a known password", e)
	}
	h := New(f, db, nil, api.New(db))
	w := call(t, h, "GET", "/system/session", "", "", 200)
	var session struct {
		Single bool       `json:"single_user_mode"`
		User   store.User `json:"user"`
	}
	if e = json.Unmarshal(w.Body.Bytes(), &session); e != nil || !session.Single || session.User.ID != id {
		t.Fatal(session, e)
	}
	call(t, h, "GET", "/system/settings", "", "", 200)
	call(t, h, "GET", "/unit/all", "", "", 200)
	call(t, h, "POST", "/unit", `{"title_short":"шт","title_full":"штука"}`, "invalid-token", 201)
	var owner int64
	if e = db.SQL.QueryRow("SELECT user_id FROM unit WHERE title_short='шт'").Scan(&owner); e != nil || owner != id {
		t.Fatal(owner, e)
	}
	call(t, h, "POST", "/login", `{}`, "", 409)
	call(t, h, "POST", "/logout", "", "", 204)
	call(t, h, "DELETE", fmt.Sprintf("/user/%d", id), "", "", 403)
	for _, tc := range []struct{ peer, host, origin, site, forwarded string }{
		{"192.168.1.5:12345", "127.0.0.1:8081", "", "", ""},
		{"127.0.0.1:12345", "attacker.example:8081", "", "", ""},
		{"127.0.0.1:12345", "127.0.0.1:8081", "http://attacker.example", "", ""},
		{"127.0.0.1:12345", "127.0.0.1:8081", "", "cross-site", ""},
		{"127.0.0.1:12345", "127.0.0.1:8081", "", "", "192.168.1.5"},
	} {
		r := httptest.NewRequest("GET", "http://127.0.0.1:8081/system/settings", nil)
		r.RemoteAddr = tc.peer
		r.Host = tc.host
		r.Header.Set("Origin", tc.origin)
		r.Header.Set("Sec-Fetch-Site", tc.site)
		r.Header.Set("X-Forwarded-For", tc.forwarded)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != 403 {
			t.Fatalf("nonlocal request allowed: %+v %d", tc, w.Code)
		}
	}
	c := f.Get()
	c.SingleUserMode = false
	body, _ := json.Marshal(c)
	call(t, h, "PUT", "/system/settings", string(body), "", 422)
	call(t, h, "PUT", fmt.Sprintf("/user/%d", id), `{"email":"local@example.test","password":"fixture-password"}`, "", 200)
	w = call(t, h, "PUT", "/system/settings", string(body), "", 200)
	if f.Get().SingleUserMode || !strings.Contains(w.Body.String(), `"restart_required":true`) {
		t.Fatal(w.Body.String())
	}
	// Saved mode is not active until restart.
	call(t, h, "GET", "/unit/all", "", "", 200)
	h = New(f, db, nil, api.New(db))
	call(t, h, "GET", "/unit/all", "", "", 401)
	call(t, h, "GET", "/system/settings", "", "", 401)
	w = call(t, h, "GET", "/system/session", "", "", 200)
	if !strings.Contains(w.Body.String(), `"single_user_mode":false`) {
		t.Fatal(w.Body.String())
	}
	w = call(t, h, "POST", "/login", `{"email":"local@example.test","password":"fixture-password"}`, "", 200)
	var login store.LoginResult
	if e = json.Unmarshal(w.Body.Bytes(), &login); e != nil || login.User.ID != id || login.Token == "" {
		t.Fatal("login failed", e)
	}
	call(t, h, "GET", "/unit/all", "", login.Token, 200)
	call(t, h, "GET", "/system/settings", "", login.Token, 200)
}
func TestExistingOwnerPreserved(t *testing.T) {
	f, db := testInstance(t)
	ctx := context.Background()
	if _, e := db.SQL.Exec("INSERT INTO \"user\"(id,name,email) VALUES(7,'Existing owner','existing@example.test'),(8,'Other','other@example.test')"); e != nil {
		t.Fatal(e)
	}
	if e := Initialize(ctx, f, db); e != nil {
		t.Fatal(e)
	}
	if f.Get().AdminUserID != 7 {
		t.Fatal("existing owner not reused")
	}
	u, e := db.User(ctx, 7)
	if e != nil || u.Name != "Existing owner" {
		t.Fatal(u, e)
	}
	var n int
	if e = db.SQL.QueryRow("SELECT count(*) FROM \"user\"").Scan(&n); e != nil || n != 2 {
		t.Fatal(n, e)
	}
}

func TestNetworkListenerInSingleUserMode(t *testing.T) {
	f, db := testInstance(t)
	if err := Initialize(context.Background(), f, db); err != nil {
		t.Fatal(err)
	}
	h := New(f, db, nil, api.New(db))
	c := f.Get()
	c.Listen = "0.0.0.0:8081"
	body, _ := json.Marshal(c)
	w := call(t, h, "PUT", "/system/settings", string(body), "", 200)
	if !strings.Contains(w.Body.String(), `"restart_required":true`) {
		t.Fatal(w.Body.String())
	}
	request := func(h http.Handler, path, peer, host, origin, site, forwarded string, want int) {
		t.Helper()
		r := httptest.NewRequest("GET", "http://"+host+path, nil)
		r.RemoteAddr = peer
		r.Header.Set("Origin", origin)
		r.Header.Set("Sec-Fetch-Site", site)
		r.Header.Set("X-Forwarded-For", forwarded)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != want {
			t.Fatalf("%s from %s host %s: %d != %d: %s", path, peer, host, w.Code, want, w.Body.String())
		}
	}
	request(h, "/system/session", "192.168.1.20:1234", "192.168.1.10:8081", "", "", "", 403)
	h = New(f, db, nil, api.New(db))
	for _, path := range []string{"/system/session", "/system/settings", "/system/access", "/unit/all"} {
		request(h, path, "192.168.1.20:1234", "192.168.1.10:8081", "http://192.168.1.10:8081", "same-origin", "", 200)
	}
	request(h, "/system/session", "[fd00::2]:1234", "[fd00::1]:8081", "", "", "", 200)
	request(h, "/system/session", "203.0.113.2:1234", "192.168.1.10:8081", "", "", "", 200)
	request(h, "/unit/all", "192.168.1.20:1234", "evil.example:8081", "", "", "", 403)
	request(h, "/unit/all", "192.168.1.20:1234", "192.168.1.10:8081", "http://evil.example", "", "", 403)
	request(h, "/unit/all", "192.168.1.20:1234", "192.168.1.10:8081", "", "cross-site", "", 403)
	request(h, "/unit/all", "192.168.1.20:1234", "192.168.1.10:8081", "", "", "8.8.8.8", 403)
}
