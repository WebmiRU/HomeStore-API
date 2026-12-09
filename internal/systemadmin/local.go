package systemadmin

import (
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"net"
	"net/http"
	"strings"
)

// In passwordless mode never accept requests through a reverse proxy or a
// non-loopback Host (DNS rebinding). Cross-origin browser requests cannot act
// as the implicit administrator.
func localRequest(r *http.Request) bool {
	peer, _, e := net.SplitHostPort(r.RemoteAddr)
	if e != nil || !net.ParseIP(peer).IsLoopback() {
		return false
	}
	host := r.Host
	if h, _, e := net.SplitHostPort(host); e == nil {
		host = h
	}
	host = strings.Trim(host, "[]")
	if !strings.EqualFold(host, "localhost") && !net.ParseIP(host).IsLoopback() {
		return false
	}
	for _, h := range []string{"Forwarded", "X-Forwarded-For", "X-Forwarded-Host", "X-Forwarded-Proto", "X-Real-IP"} {
		if r.Header.Get(h) != "" {
			return false
		}
	}
	if site := r.Header.Get("Sec-Fetch-Site"); site != "" && site != "same-origin" && site != "none" {
		return false
	}
	scheme := "http"
	if r.TLS != nil {
		scheme = "https"
	}
	if origin := r.Header.Get("Origin"); origin != "" && !strings.EqualFold(origin, scheme+"://"+r.Host) {
		return false
	}
	return true
}
func sameDatabase(a, b appconfig.Database) bool {
	if a.Driver != b.Driver {
		return false
	}
	if a.Driver == "sqlite" {
		return a.SQLitePath == b.SQLitePath
	}
	return a.Postgres.Host == b.Postgres.Host && a.Postgres.Port == b.Postgres.Port && a.Postgres.Database == b.Postgres.Database
}
