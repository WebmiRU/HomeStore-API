package systemadmin

import (
	"net"
	"net/http"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
)

// The configured listener determines network exposure, independently of
// authentication mode. Retain origin and literal-Host checks to protect
// passwordless instances against cross-origin requests and DNS rebinding.
func localRequest(r *http.Request, loopbackOnly bool) bool {
	peer, _, e := net.SplitHostPort(r.RemoteAddr)
	ip := net.ParseIP(peer)
	if e != nil || ip == nil || (loopbackOnly && !ip.IsLoopback()) {
		return false
	}
	host := r.Host
	if h, _, e := net.SplitHostPort(host); e == nil {
		host = h
	}
	host = strings.Trim(host, "[]")
	hostIP := net.ParseIP(host)
	if !strings.EqualFold(host, "localhost") && (hostIP == nil || (loopbackOnly && !hostIP.IsLoopback())) {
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

// A browser on the server itself can connect using a bound LAN address
// rather than loopback. Keep authenticated remote administration HTTPS-only.
func thisComputer(peer string) bool {
	ip := net.ParseIP(peer)
	if ip == nil {
		return false
	}
	if ip.IsLoopback() {
		return true
	}
	addrs, err := net.InterfaceAddrs()
	if err != nil {
		return false
	}
	for _, addr := range addrs {
		if network, ok := addr.(*net.IPNet); ok && network.IP.Equal(ip) {
			return true
		}
	}
	return false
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
