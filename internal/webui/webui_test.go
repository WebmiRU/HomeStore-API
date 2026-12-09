package webui

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"testing/fstest"
)

func TestRouting(t *testing.T) {
	api := http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.Write([]byte("API:" + r.URL.Path)) })
	assets := fstest.MapFS{"index.html": {Data: []byte("<html>SPA</html>")}, "_nuxt/a.js": {Data: []byte("asset")}}
	h := Handler(api, assets)
	for _, c := range []struct {
		method, path, body string
		status             int
	}{
		{"GET", "/", "SPA", 200}, {"GET", "/login", "SPA", 200}, {"GET", "/item/7", "SPA", 200},
		{"GET", "/api/unit/all", "API:/unit/all", 200}, {"POST", "/api/login", "API:/login", 200},
		{"GET", "/image/key/hash", "API:/image/key/hash", 200}, {"GET", "/files/a.svg", "API:/files/a.svg", 200},
		{"GET", "/health", "API:/health", 200}, {"GET", "/_nuxt/a.js", "asset", 200},
		{"GET", "/_nuxt/missing.js", "404", 404}, {"POST", "/item/7", "Method Not Allowed", 405},
	} {
		w := httptest.NewRecorder()
		h.ServeHTTP(w, httptest.NewRequest(c.method, c.path, nil))
		if w.Code != c.status || !strings.Contains(w.Body.String(), c.body) {
			t.Errorf("%s %s: %d %q", c.method, c.path, w.Code, w.Body.String())
		}
	}
	w := httptest.NewRecorder()
	Handler(api, fstest.MapFS{}).ServeHTTP(w, httptest.NewRequest("GET", "/unit/all", nil))
	if w.Body.String() != "API:/unit/all" {
		t.Fatal(w.Body.String())
	}
}
