package api

import (
	"errors"
	"fmt"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func labelPresetHandler(repo store.Repository) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.LabelPresetRepository)
		if !ok {
			internalError(w, errors.New("label preset repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		fail := func(err error) {
			var ref *store.ReferenceError
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "No query results for model [App\\Models\\LabelPreset] " + r.PathValue("model")})
			case errors.Is(err, store.ErrPresetSystem):
				msg := "Системный шаблон нельзя изменять"
				if r.Method == "DELETE" {
					msg = "Системный шаблон нельзя удалить"
				}
				jsonResponse(w, 403, map[string]string{"message": msg})
			case errors.Is(err, store.ErrPresetTitle):
				dictionaryValidation(w, "title", "The title has already been taken.")
			case errors.As(err, &ref):
				dictionaryValidation(w, ref.Field, "The selected font id is invalid.")
			default:
				internalError(w, err)
			}
		}
		if !valid {
			fail(store.ErrNotFound)
			return
		}
		if r.Method == "GET" && id == 0 {
			page, _ := strconv.ParseInt(r.URL.Query().Get("page"), 10, 64)
			if page < 1 || page > 1<<40 {
				page = 1
			}
			list, total, err := s.LabelPresets(r.Context(), actor, 15, (page-1)*15)
			if err != nil {
				fail(err)
				return
			}
			paginateUnits(w, r, list, page, total)
			return
		}
		if r.Method == "GET" {
			x, err := s.LabelPreset(r.Context(), actor, id)
			if err != nil {
				fail(err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": x})
			return
		}
		if r.Method == "DELETE" {
			if err := s.DeleteLabelPreset(r.Context(), actor, id, clientIP(r), r.UserAgent()); err != nil {
				fail(err)
				return
			}
			w.WriteHeader(204)
			return
		}
		if id != 0 {
			if _, err := s.LabelPreset(r.Context(), actor, id); err != nil {
				fail(err)
				return
			}
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		patch := map[string]any{}
		if raw, exists := body["title"]; exists || id == 0 {
			v, ok := raw.(string)
			v = strings.TrimSpace(v)
			if !ok || v == "" || utf8.RuneCountInString(v) > 500 {
				dictionaryValidation(w, "title", "Invalid title.")
				return
			}
			patch["title"] = v
		}
		for _, f := range store.PresetNumericFields {
			raw, exists := body[f.Name]
			if !exists && id != 0 {
				continue
			}
			v, ok := floatInput(raw)
			if !ok || v < f.Min || v > 100000 {
				dictionaryValidation(w, f.Name, fmt.Sprintf("The %s field must be a number between %g and 100000.", strings.ReplaceAll(f.Name, "_", " "), f.Min))
				return
			}
			patch[f.Name] = v
		}
		if raw, exists := body["barcode_position"]; exists || id == 0 {
			v, ok := raw.(string)
			if !ok || !slices.Contains([]string{"left", "right", "top", "bottom"}, v) {
				dictionaryValidation(w, "barcode_position", "The selected barcode position is invalid.")
				return
			}
			patch["barcode_position"] = v
		}
		if raw, exists := body["show_text"]; exists {
			v, ok := boolInput(raw)
			if !ok {
				dictionaryValidation(w, "show_text", "The show text field must be true or false.")
				return
			}
			patch["show_text"] = v
		}
		if raw, exists := body["font_id"]; exists {
			if raw == nil || raw == "" {
				patch["font_id"] = nil
			} else {
				id, ok := intInput(raw)
				if !ok {
					dictionaryValidation(w, "font_id", "The font id field must be an integer.")
					return
				}
				patch["font_id"] = id
			}
		}
		x, err := s.SaveLabelPreset(r.Context(), actor, id, patch, clientIP(r), r.UserAgent())
		if err != nil {
			fail(err)
			return
		}
		status := 200
		if id == 0 {
			status = 201
		}
		jsonResponse(w, status, map[string]any{"data": x})
	}
}
