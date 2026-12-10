package api

import (
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"net/http"
	"slices"
	"strings"
	"unicode/utf8"
)

func optionsHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.OptionRepository)
		if !ok {
			internalError(w, errors.New("option repository unavailable"))
			return
		}
		owner := r.Context().Value(ownerKey{}).(int64)
		if r.Method == "GET" {
			o, err := s.Options(r.Context(), owner)
			if err != nil {
				internalError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": o})
			return
		}
		r.Body = http.MaxBytesReader(w, r.Body, 1<<20)
		var values map[string]any
		if err := json.NewDecoder(r.Body).Decode(&values); err != nil {
			jsonResponse(w, 400, map[string]string{"message": "Invalid JSON"})
			return
		}
		var patch store.OptionPatch
		messages := map[string][]string{}
		keys := []string{}
		add := func(key, ru, en string) {
			if english(r) {
				ru = en
			}
			if _, ok := messages[key]; !ok {
				keys = append(keys, key)
			}
			messages[key] = append(messages[key], ru)
		}
		for _, f := range []struct {
			name, ru, en string
			dest         **[]string
		}{
			{"menu_order", "Порядок пунктов меню — список ключей.", "Menu order must be a list of keys.", &patch.MenuOrder},
			{"menu_hidden", "Скрытые пункты меню — список ключей.", "Hidden menu items must be a list of keys.", &patch.MenuHidden},
		} {
			raw, exists := values[f.name]
			if !exists {
				continue
			}
			items, ok := raw.([]any)
			if !ok {
				add(f.name, f.ru, f.en)
				continue
			}
			if len(items) > 200 {
				add(f.name, "Пунктов меню больше двухсот быть не может.", "There cannot be more than 200 menu items.")
				continue
			}
			clean := []string{}
			for i, x := range items {
				k := fmt.Sprintf("%s.%d", f.name, i)
				v, ok := x.(string)
				v = strings.TrimSpace(v)
				if x == nil || ok && v == "" {
					add(k, "Пункт меню не может быть пустым.", "A menu item cannot be empty.")
					continue
				}
				if !ok {
					add(k, "Ключ пункта меню — строка.", "A menu item key must be a string.")
					continue
				}
				if utf8.RuneCountInString(v) > 64 {
					add(k, "Ключ пункта меню длиннее 64 символов — такого быть не должно.", "A menu item key must not exceed 64 characters.")
					continue
				}
				if !slices.Contains(clean, v) {
					clean = append(clean, v)
				}
			}
			*f.dest = &clean
		}
		for _, f := range []struct {
			name, ru, en string
			allowed      []string
			dest         **string
		}{
			{"operation_mode", "Режим работы может быть только «Поиск», «Пополнение» или «Списание».", "Invalid operation mode.", []string{"search", "replenish", "writeoff"}, &patch.OperationMode},
			{"locale", "The selected locale is invalid.", "The selected locale is invalid.", []string{"ru", "en"}, &patch.Locale},
			{"theme", "Тема может быть только «Тёмная», «Светлая» или «Как в системе».", "Invalid theme.", []string{"dark", "light", "system"}, &patch.Theme},
			{"accent", "Акцент может быть только один из предложенных в настройках.", "Invalid accent.", []string{"green", "purple", "blue", "amber", "red", "teal", "pink", "slate"}, &patch.Accent},
			{"link_click", "Клик по ссылке бывает только переходом или отбором.", "Invalid link click action.", []string{"navigate", "filter"}, &patch.LinkClick},
		} {
			raw, exists := values[f.name]
			if !exists {
				continue
			}
			v, ok := raw.(string)
			v = strings.TrimSpace(v)
			if !ok || !slices.Contains(f.allowed, v) {
				add(f.name, f.ru, f.en)
				continue
			}
			*f.dest = &v
		}
		if raw, exists := values["remember_operation_mode"]; exists {
			var value bool
			valid := true
			switch x := raw.(type) {
			case bool:
				value = x
			case float64:
				valid = x == 0 || x == 1
				value = x == 1
			case string:
				valid = x == "0" || x == "1"
				value = x == "1"
			default:
				valid = false
			}
			if valid {
				patch.RememberOperationMode = &value
			} else {
				add("remember_operation_mode", "Запоминать режим работы — да или нет.", "Remember operation mode must be true or false.")
			}
		}
		if len(keys) > 0 {
			message := messages[keys[0]][0]
			if len(keys) == 2 {
				message += " (and 1 more error)"
			} else if len(keys) > 2 {
				message += fmt.Sprintf(" (and %d more errors)", len(keys)-1)
			}
			jsonResponse(w, 422, map[string]any{"message": message, "errors": messages})
			return
		}
		o, err := s.SaveOptions(r.Context(), owner, patch, clientIP(r), r.UserAgent())
		if err != nil {
			internalError(w, err)
			return
		}
		jsonResponse(w, 200, map[string]any{"data": o})
	}
}
