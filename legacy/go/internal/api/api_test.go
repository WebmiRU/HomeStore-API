package api

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"regexp"
	"strings"
	"testing"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

type fakeRepo struct{ owner int64 }

func (f *fakeRepo) Login(_ context.Context, email, password, _, _ string) (store.LoginResult, error) {
	if password != "correct" {
		return store.LoginResult{}, store.ErrCredentials
	}
	return store.LoginResult{Token: "valid", User: store.User{ID: 42, Email: email}}, nil
}
func (f *fakeRepo) Logout(_ context.Context, _ int64, _, _, _ string) error { return nil }
func (f *fakeRepo) Authenticate(_ context.Context, token, _, _ string) (int64, error) {
	if token != "valid" {
		return 0, store.ErrUnauthorized
	}
	return 42, nil
}
func (f *fakeRepo) Units(_ context.Context, owner int64) ([]store.Unit, error) {
	f.owner = owner
	return []store.Unit{{ID: 7, UserID: owner, TitleShort: "кг", TitleFull: "килограмм"}}, nil
}

func TestAllProtectedRoutesRejectAnonymous(t *testing.T) {
	h := New(&fakeRepo{})
	for _, route := range Routes() {
		if !route.Auth {
			continue
		}
		t.Run(route.Method+route.Path, func(t *testing.T) {
			w := httptest.NewRecorder()
			r := httptest.NewRequest(route.Method, SamplePath(route.Path), nil)
			h.ServeHTTP(w, r)
			if w.Code != 401 || strings.TrimSpace(w.Body.String()) != "{\"message\":\"Необходима авторизация\"}" {
				t.Fatalf("%d: %s", w.Code, w.Body.String())
			}
		})
	}
}
func TestHealth(t *testing.T) {
	w := httptest.NewRecorder()
	New(nil).ServeHTTP(w, httptest.NewRequest("GET", "/health", nil))
	if w.Code != 200 || strings.TrimSpace(w.Body.String()) != "{\"status\":\"ok\",\"version\":\"1.0.0\"}" {
		t.Fatal(w.Code, w.Body.String())
	}
}
func TestUnitAll(t *testing.T) {
	f := &fakeRepo{}
	h := New(f)
	for _, token := range []string{"invalid", "valid"} {
		r := httptest.NewRequest("GET", "/unit/all", nil)
		r.Header.Set("Authorization", "Bearer "+token)
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if token == "invalid" {
			if w.Code != 401 {
				t.Fatal(w.Code)
			}
			continue
		}
		var result struct{ Data []store.Unit }
		if w.Code != 200 || json.Unmarshal(w.Body.Bytes(), &result) != nil || len(result.Data) != 1 || f.owner != 42 || result.Data[0].UserID != 42 {
			t.Fatal(w.Code, w.Body.String())
		}
	}
}
func TestUnportedRoutesNeverPretendSuccess(t *testing.T) {
	h := New(&fakeRepo{})
	for _, route := range Routes() {
		if route.Implemented {
			continue
		}
		r := httptest.NewRequest(route.Method, SamplePath(route.Path), nil)
		r.Header.Set("Authorization", "Bearer valid")
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != http.StatusNotImplemented {
			t.Fatalf("%s %s: %d", route.Method, route.Path, w.Code)
		}
	}
}

var parameter = regexp.MustCompile(`\{[^}]+\}`)

func SamplePath(path string) string {
	return parameter.ReplaceAllStringFunc(path, func(p string) string {
		if p == "{hash}" {
			return strings.Repeat("a", 64)
		}
		if p == "{thumb}" {
			return "48x48_cover"
		}
		if p == "{section}" {
			return "item"
		}
		return "999999"
	})
}
