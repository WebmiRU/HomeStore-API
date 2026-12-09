// Package webui serves the compiled SPA from the executable, without Node.js.
package webui

import (
	"embed"
	"errors"
	"io/fs"
	"net/http"
	"path"
	"strings"
)

//go:embed all:dist
var embedded embed.FS

func Assets() fs.FS {
	sub, err := fs.Sub(embedded, "dist")
	if err != nil {
		panic(err)
	}
	return sub
}

func Ready() bool {
	info, err := fs.Stat(Assets(), "index.html")
	return err == nil && !info.IsDir() && info.Size() > 0
}

// Handler preserves the original root API paths in API-only builds. When
// a SPA is embedded, /api/* is its API namespace. /image and /files are
// reserved for backend resources and must not silently serve index.html.
func Handler(api http.Handler, assets fs.FS) http.Handler {
	_, err := fs.Stat(assets, "index.html")
	ready := err == nil
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		p := r.URL.Path
		if p == "/api" || strings.HasPrefix(p, "/api/") {
			http.StripPrefix("/api", api).ServeHTTP(w, r)
			return
		}
		if !ready || p == "/health" || strings.HasPrefix(p, "/image/") || strings.HasPrefix(p, "/files/") {
			api.ServeHTTP(w, r)
			return
		}
		if r.Method != http.MethodGet && r.Method != http.MethodHead {
			http.Error(w, "Method Not Allowed", http.StatusMethodNotAllowed)
			return
		}
		name := strings.TrimPrefix(path.Clean(p), "/")
		if name == "" || name == "." {
			name = "index.html"
		}
		if info, err := fs.Stat(assets, name); err == nil && !info.IsDir() {
			if strings.HasPrefix(name, "_nuxt/") {
				w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
			} else {
				w.Header().Set("Cache-Control", "no-cache")
			}
			http.ServeFileFS(w, r, assets, name)
			return
		} else if err != nil && !errors.Is(err, fs.ErrNotExist) {
			http.Error(w, "Unable to read embedded asset", 500)
			return
		}
		if path.Ext(name) != "" || strings.HasPrefix(name, "_nuxt/") {
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Cache-Control", "no-cache")
		// Serve the SPA shell for deep links, including /login and /item/123.
		// ServeFileFS redirects paths ending in /index.html; here we use a
		// cloned URL to retain the browser's real route.
		http.ServeFileFS(w, r, assets, "index.html")
	})
}
