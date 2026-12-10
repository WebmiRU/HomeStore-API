package api

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestLoginValidationAndThrottle(t *testing.T) {
	h := New(&fakeRepo{})
	for _, c := range []struct {
		body, locale, want string
		status             int
	}{
		{`{"email":"a@example.test","password":"wrong"}`, "ru", "Неверный e-mail или пароль", 422},
		{`{"email":"a@example.test","password":"wrong"}`, "en-US", "Wrong e-mail or password", 422},
		{`{"email":"a@example.test"}`, "ru", "Укажите пароль", 422},
		{`{"email":"a@example.test","password":"correct"}`, "ru", `"token":"valid"`, 200},
	} {
		r := httptest.NewRequest(http.MethodPost, "/login", strings.NewReader(c.body))
		r.Header.Set("Accept-Language", c.locale)
		r.Header.Set("Content-Type", "application/json")
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != c.status || !strings.Contains(w.Body.String(), c.want) {
			t.Fatal(w.Code, w.Body.String())
		}
	}
	for i := 4; i < 11; i++ {
		r := httptest.NewRequest("POST", "/login", strings.NewReader("{}"))
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if i < 10 && w.Code != 422 || i == 10 && (w.Code != 429 || w.Header().Get("Retry-After") == "") {
			t.Fatal(i, w.Code, w.Body.String())
		}
	}
}
