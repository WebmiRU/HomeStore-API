package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"net/mail"
	"strconv"
	"strings"
	"unicode/utf8"
)

func userHandler(repo store.Repository, all bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.UserRepository)
		if !ok {
			internalError(w, errors.New("user repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		var id int64
		missing := func() {
			jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\UserProfile] " + r.PathValue("model")})
		}
		fail := func(err error) {
			switch {
			case errors.Is(err, store.ErrNotFound):
				missing()
			case errors.Is(err, store.ErrForbidden):
				jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
			case errors.Is(err, store.ErrDuplicateEmail):
				dictionaryValidation(w, "email", "The email has already been taken.")
			case errors.Is(err, store.ErrPasswordLength):
				dictionaryValidation(w, "password", "The password must not exceed 72 bytes.")
			default:
				internalError(w, err)
			}
		}
		if raw := r.PathValue("model"); raw != "" {
			var err error
			id, err = strconv.ParseInt(raw, 10, 64)
			if err != nil || id <= 0 {
				missing()
				return
			}
		}
		if r.Method == "GET" && id == 0 {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			limit, offset := int64(15), (page-1)*15
			if all {
				limit = 0
				offset = 0
			}
			list, total, err := s.Users(r.Context(), limit, offset)
			if err != nil {
				fail(err)
				return
			}
			if all {
				jsonResponse(w, 200, map[string]any{"data": list})
			} else {
				paginateUnits(w, r, list, page, total)
			}
			return
		}
		if r.Method == "GET" {
			u, err := s.User(r.Context(), id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": u})
			return
		}
		// Legacy permits changing another account including its password.
		// Fail closed until an explicit account-administration role exists.
		if id != 0 && id != actor {
			fail(store.ErrForbidden)
			return
		}
		if r.Method == "DELETE" {
			if localActor(r) > 0 {
				fail(store.ErrForbidden)
				return
			}
			if err := s.DeleteUser(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.User(r.Context(), id); err != nil {
				fail(err)
				return
			}
		}
		r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
		var body map[string]any
		if err := json.NewDecoder(r.Body).Decode(&body); err != nil {
			jsonResponse(w, 400, map[string]string{"message": "Invalid JSON"})
			return
		}
		var patch store.UserPatch
		for _, f := range []struct {
			key  string
			dest **string
		}{{"name", &patch.Name}, {"email", &patch.Email}, {"password", &patch.Password}} {
			raw, exists := body[f.key]
			if !exists && id != 0 {
				continue
			}
			v, valid := raw.(string)
			if f.key != "password" {
				v = strings.TrimSpace(v)
			}
			if id != 0 && f.key == "password" && (raw == nil || valid && v == "") {
				continue
			}
			switch {
			case id == 0 && (raw == nil || valid && strings.TrimSpace(v) == ""):
				dictionaryValidation(w, f.key, "The "+f.key+" field is required.")
				return
			case !valid || strings.TrimSpace(v) == "":
				dictionaryValidation(w, f.key, "The "+f.key+" field must be a string.")
				return
			case utf8.RuneCountInString(v) > 255:
				dictionaryValidation(w, f.key, fmt.Sprintf("The %s field must not be greater than 255 characters.", f.key))
				return
			}
			if f.key == "email" {
				if addr, err := mail.ParseAddress(v); err != nil || addr.Address != v {
					dictionaryValidation(w, "email", "The email field must be a valid email address.")
					return
				}
			}
			if f.key == "password" && utf8.RuneCountInString(v) < 6 {
				dictionaryValidation(w, "password", "The password field must be at least 6 characters.")
				return
			}
			*f.dest = &v
		}
		u, err := s.SaveUser(r.Context(), actor, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": u})
	}
}
