package api

import (
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/mail"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

type loginWindow struct {
	until time.Time
	count int
}
type loginLimiter struct {
	mu      sync.Mutex
	windows map[string]loginWindow
}

func (l *loginLimiter) allow(ip string) (int, int, bool) {
	l.mu.Lock()
	defer l.mu.Unlock()
	now := time.Now()
	for k, v := range l.windows {
		if !now.Before(v.until) {
			delete(l.windows, k)
		}
	}
	w, ok := l.windows[ip]
	if !ok {
		if len(l.windows) >= 10000 {
			return 0, 60, false
		}
		w = loginWindow{until: now.Add(time.Minute)}
	}
	retry := int(time.Until(w.until).Seconds()) + 1
	if w.count >= 10 {
		return 0, retry, false
	}
	w.count++
	l.windows[ip] = w
	return 10 - w.count, retry, true
}
func clientIP(r *http.Request) string {
	ip, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		return r.RemoteAddr
	}
	return ip
}
func english(r *http.Request) bool {
	first := strings.Split(r.Header.Get("Accept-Language"), ",")[0]
	first = strings.TrimSpace(strings.Split(first, ";")[0])
	return strings.ToLower(strings.Split(first, "-")[0]) == "en"
}
func loginHandler(repo store.Repository, limiter *loginLimiter) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		remaining, retry, allowed := limiter.allow(clientIP(r))
		w.Header().Set("X-RateLimit-Limit", "10")
		w.Header().Set("X-RateLimit-Remaining", strconv.Itoa(remaining))
		if !allowed {
			w.Header().Set("Retry-After", strconv.Itoa(retry))
			jsonResponse(w, 429, map[string]string{"message": "Too Many Attempts."})
			return
		}
		r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
		var values map[string]any
		dec := json.NewDecoder(r.Body)
		if strings.HasPrefix(r.Header.Get("Content-Type"), "application/x-www-form-urlencoded") {
			if err := r.ParseForm(); err != nil {
				jsonResponse(w, 400, map[string]string{"message": "Invalid request"})
				return
			}
			values = map[string]any{"email": r.PostForm.Get("email"), "password": r.PostForm.Get("password")}
		} else {
			err := dec.Decode(&values)
			if err != nil && !errors.Is(err, io.EOF) {
				jsonResponse(w, 400, map[string]string{"message": "Invalid JSON"})
				return
			}
		}
		email, eok := values["email"].(string)
		email = strings.TrimSpace(email)
		password, pok := values["password"].(string)
		messages := map[string][]string{}
		add := func(field, ru, en string) {
			if english(r) {
				ru = en
			}
			messages[field] = []string{ru}
		}
		if !eok && values["email"] != nil {
			add("email", "The email field must be a string.", "The email field must be a string.")
		} else if email == "" {
			add("email", "Укажите e-mail", "Enter an e-mail")
		} else if addr, err := mail.ParseAddress(email); err != nil || addr.Address != email || !strings.Contains(email, "@") {
			add("email", "Введён некорректный e-mail", "Not a valid e-mail")
		}
		if !pok && values["password"] != nil {
			add("password", "The password field must be a string.", "The password field must be a string.")
		} else if strings.TrimSpace(password) == "" {
			add("password", "Укажите пароль", "Enter a password")
		}
		if len(messages) > 0 {
			first := ""
			for _, key := range []string{"email", "password"} {
				if len(messages[key]) > 0 {
					first = messages[key][0]
					break
				}
			}
			if len(messages) > 1 {
				first += " (and 1 more error)"
			}
			jsonResponse(w, 422, map[string]any{"message": first, "errors": messages})
			return
		}
		result, err := repo.Login(r.Context(), email, password, clientIP(r), r.UserAgent())
		if errors.Is(err, store.ErrCredentials) {
			add("email", "Неверный e-mail или пароль", "Wrong e-mail or password")
			jsonResponse(w, 422, map[string]any{"message": messages["email"][0], "errors": messages})
			return
		}
		if err != nil {
			internalError(w, err)
			return
		}
		jsonResponse(w, 200, result)
	}
}
func logoutHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		token, _ := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
		if err := repo.Logout(r.Context(), r.Context().Value(ownerKey{}).(int64), token, clientIP(r), r.UserAgent()); err != nil {
			internalError(w, err)
			return
		}
		w.WriteHeader(http.StatusNoContent)
	}
}
