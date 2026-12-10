package api

import (
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/labelpdf"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

var printFilename = regexp.MustCompile("[^a-zA-Z0-9а-яА-Я_-]")

func labelPDFHandler(repo store.Repository, route string, fonts fs.FS) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.PrintRepository)
		if !ok {
			internalError(w, errors.New("print repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		fail := func(err error) {
			switch {
			case errors.Is(err, store.ErrNotFound):
				jsonResponse(w, 404, map[string]string{"message": "Not Found"})
			case errors.Is(err, store.ErrPrintPreset) || errors.Is(err, store.ErrPrintEmpty) || errors.Is(err, store.ErrLabelCount):
				jsonResponse(w, 422, map[string]string{"error": err.Error()})
			default:
				internalError(w, err)
			}
		}
		invalid := func(err error) {
			jsonResponse(w, 422, map[string]any{"error": err.Error(), "errors": map[string][]string{"options": {err.Error()}}})
		}
		opts := labelpdf.Defaults()
		var job store.PrintJob
		var err error
		name := "labels.pdf"
		if route == "/label/generate" {
			b, ok := requestMap(w, r)
			if !ok {
				return
			}
			list, ok := b["labels"].([]any)
			if !ok || len(list) == 0 || len(list) > 10000 {
				dictionaryValidation(w, "labels", "Invalid labels array.")
				return
			}
			for i, raw := range list {
				m, ok := raw.(map[string]any)
				if !ok {
					dictionaryValidation(w, fmt.Sprintf("labels.%d", i), "Invalid label.")
					return
				}
				code, cok := m["code"].(string)
				title, tok := m["title"].(string)
				if !cok || strings.TrimSpace(code) == "" || utf8.RuneCountInString(code) > 255 {
					dictionaryValidation(w, fmt.Sprintf("labels.%d.code", i), "Invalid code.")
					return
				}
				if !tok || utf8.RuneCountInString(title) > 500 {
					dictionaryValidation(w, fmt.Sprintf("labels.%d.title", i), "Invalid title.")
					return
				}
				job.Labels = append(job.Labels, labelpdf.Label{Code: code, Title: title})
			}
			if raw, exists := b["options"]; exists {
				m, ok := raw.(map[string]any)
				if !ok {
					dictionaryValidation(w, "options", "Invalid options.")
					return
				}
				for _, f := range store.PresetNumericFields {
					if raw, ok := m[f.Name]; ok {
						n, valid := floatInput(raw)
						if !valid {
							dictionaryValidation(w, "options."+f.Name, "Invalid number.")
							return
						}
						m[f.Name] = n
					}
				}
				opts, err = labelpdf.FromMap(m)
				if err != nil {
					invalid(err)
					return
				}
			}
		} else if route == "/code/orphans/preview" {
			days, ok := orphanAge(w, r)
			if !ok {
				return
			}
			job, err = s.OrphanPrintJob(r.Context(), actor, days, time.Now())
			if errors.Is(err, store.ErrPrintEmpty) {
				jsonResponse(w, 422, map[string]string{"error": "Нет кодов для предпросмотра"})
				return
			}
			if err != nil {
				fail(err)
				return
			}
			opts = labelpdf.Mini()
			if job.Options != nil {
				opts, err = labelpdf.FromMap(job.Options)
				if err != nil {
					invalid(err)
					return
				}
			}
			name = "orphaned-codes.pdf"
		} else {
			id, err := strconv.ParseInt(r.PathValue("labelList"), 10, 64)
			if err != nil || id < 1 {
				fail(store.ErrNotFound)
				return
			}
			job, err = s.LabelPrintJob(r.Context(), actor, id)
			if err != nil {
				fail(err)
				return
			}
			opts, err = labelpdf.FromMap(job.Options)
			if err != nil {
				invalid(err)
				return
			}
			name = "labels-" + printFilename.ReplaceAllString(job.Title, "_") + ".pdf"
		}
		pdf, err := labelpdf.Render(fonts, job.Labels, opts)
		if errors.Is(err, labelpdf.ErrFontsUnavailable) {
			jsonResponse(w, 503, map[string]string{"error": err.Error()})
			return
		}
		if err != nil {
			invalid(err)
			return
		}
		if route == "/label/generate" {
			if err = s.RecordLabelPrint(r.Context(), actor, len(job.Labels), clientIP(r), r.UserAgent()); err != nil {
				internalError(w, err)
				return
			}
		}
		if route == "/code/orphans/preview" {
			w.Header().Set("X-Codes-Total", strconv.FormatInt(job.Total, 10))
			w.Header().Set("X-Codes-Rendered", strconv.Itoa(len(job.Labels)))
		}
		w.Header().Set("Content-Type", "application/pdf")
		if name == "labels.pdf" || name == "orphaned-codes.pdf" {
			w.Header().Set("Content-Disposition", "attachment; filename=\""+name+"\"")
		} else {
			w.Header().Set("Content-Disposition", "attachment; filename=\"labels.pdf\"; filename*=UTF-8''"+url.PathEscape(name))
		}
		w.Header().Set("Content-Length", strconv.Itoa(len(pdf)))
		w.WriteHeader(200)
		_, _ = w.Write(pdf)
	}
}
