package api

import (
	"bytes"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"io"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"
)

func imageError(w http.ResponseWriter, err error) {
	switch {
	case errors.Is(err, store.ErrNotFound):
		jsonResponse(w, 404, map[string]string{"message": "Not Found"})
	case errors.Is(err, store.ErrForbidden):
		jsonResponse(w, 403, map[string]string{"message": "Forbidden"})
	case errors.Is(err, media.ErrInvalidImage), errors.Is(err, media.ErrImageSize), errors.Is(err, media.ErrImageDimensions), errors.Is(err, media.ErrUnsafeSVG):
		dictionaryValidation(w, "file", err.Error())
	default:
		internalError(w, err)
	}
}
func uploadBytes(w http.ResponseWriter, r *http.Request) (string, []byte, bool) {
	r.Body = http.MaxBytesReader(w, r.Body, media.MaxOriginalBytes+(1<<20))
	if err := r.ParseMultipartForm(1 << 20); err != nil {
		dictionaryValidation(w, "file", "Invalid image upload.")
		return "", nil, false
	}
	defer r.MultipartForm.RemoveAll()
	f, h, err := r.FormFile("file")
	if err != nil {
		dictionaryValidation(w, "file", "The file field is required.")
		return "", nil, false
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, media.MaxOriginalBytes+1))
	if err != nil {
		internalError(w, err)
		return "", nil, false
	}
	if len(data) > media.MaxOriginalBytes {
		imageError(w, media.ErrImageSize)
		return "", nil, false
	}
	return h.Filename, data, true
}
func imageHandler(repo store.Repository, route string) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.ImageRepository)
		if !ok {
			internalError(w, errors.New("image repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		ctx := r.Context()
		entity := ""
		var id int64
		if route != "/image" {
			entity = strings.Split(route, "/")[2]
			var valid bool
			id, valid = inputID(r, "model")
			if !valid || id <= 0 {
				imageError(w, store.ErrNotFound)
				return
			}
		}
		if strings.HasSuffix(route, "/reorder") {
			body, ok := requestMap(w, r)
			if !ok {
				return
			}
			raw, ok := body["ids"].([]any)
			if !ok || len(raw) > 10000 {
				dictionaryValidation(w, "ids", "The ids field must be an array.")
				return
			}
			ids := []int64{}
			seen := map[int64]bool{}
			for _, v := range raw {
				n, ok := signedIntInput(v)
				if !ok || n <= 0 || seen[n] {
					dictionaryValidation(w, "ids", "The ids must be distinct positive integers.")
					return
				}
				seen[n] = true
				ids = append(ids, n)
			}
			if err := s.ReorderImages(ctx, actor, entity, id, ids, clientIP(r), r.UserAgent()); err != nil {
				imageError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]any{"ids": ids})
			return
		}
		if r.Method == "POST" {
			name, data, ok := uploadBytes(w, r)
			if !ok {
				return
			}
			x, attached, err := s.UploadImage(ctx, actor, entity, id, name, data, clientIP(r), r.UserAgent())
			if err != nil {
				imageError(w, err)
				return
			}
			result := map[string]any{"data": x}
			status := 201
			if entity != "" {
				result["attached"] = attached
				result["duplicates_removed"] = 0
				if !attached {
					status = 200
				}
			}
			jsonResponse(w, status, result)
			return
		}
		image, valid := inputID(r, "image")
		if !valid || image <= 0 {
			imageError(w, store.ErrNotFound)
			return
		}
		if r.Method == "DELETE" {
			if err := s.DetachImage(ctx, actor, entity, id, image, clientIP(r), r.UserAgent()); err != nil {
				imageError(w, err)
				return
			}
			w.WriteHeader(204)
			return
		}
		body, ok := requestMap(w, r)
		if !ok {
			return
		}
		var alt *string
		if raw := body["alt"]; raw != nil {
			value, ok := raw.(string)
			if !ok || utf8.RuneCountInString(value) > 255 {
				dictionaryValidation(w, "alt", "The alt field must be a string of at most 255 characters.")
				return
			}
			value = strings.TrimSpace(value)
			if value != "" {
				alt = &value
			}
		}
		x, err := s.EditImage(ctx, actor, entity, id, image, alt, clientIP(r), r.UserAgent())
		if err != nil {
			imageError(w, err)
			return
		}
		jsonResponse(w, 200, map[string]any{"data": x})
	}
}
func imageReadHandler(repo store.Repository, original bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.ImageRepository)
		if !ok {
			http.NotFound(w, r)
			return
		}
		key, hash, path := r.PathValue("thumb"), r.PathValue("hash"), ""
		if original {
			filename := r.PathValue("filename")
			hash, _, ok = strings.Cut(filename, ".")
			if !ok {
				http.NotFound(w, r)
				return
			}
			path = "images/src/" + filename
		}
		b, mime, err := s.ReadImage(r.Context(), key, hash, path)
		if err != nil {
			imageError(w, err)
			return
		}
		switch mime {
		case "image/svg+xml", "image/png", "image/jpeg", "image/webp", "image/avif":
		default:
			http.NotFound(w, r)
			return
		}
		w.Header().Set("Content-Type", mime)
		w.Header().Set("X-Content-Type-Options", "nosniff")
		w.Header().Set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; sandbox")
		w.Header().Set("Cache-Control", "public, max-age=31536000, immutable")
		http.ServeContent(w, r, "", time.Time{}, bytes.NewReader(b))
	}
}

func profileImageHandler(repo store.Repository, avatar bool) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		s, ok := repo.(store.ImageRepository)
		if !ok {
			internalError(w, errors.New("image repository unavailable"))
			return
		}
		actor := r.Context().Value(ownerKey{}).(int64)
		id, valid := inputID(r, "model")
		if !valid || id <= 0 {
			imageError(w, store.ErrNotFound)
			return
		}
		if avatar && id != actor {
			imageError(w, store.ErrForbidden)
			return
		}
		var name string
		var data []byte
		if r.Method != "DELETE" {
			name, data, ok = uploadBytes(w, r)
			if !ok {
				return
			}
			if len(data) > 5<<20 {
				dictionaryValidation(w, "file", "Размер файла не должен превышать 5 МБ")
				return
			}
		}
		if avatar {
			x, err := s.SaveUserAvatar(r.Context(), actor, id, name, data, clientIP(r), r.UserAgent())
			if err != nil {
				imageError(w, err)
				return
			}
			jsonResponse(w, 200, map[string]any{"data": x})
			return
		}
		x, err := s.SaveVendorLogo(r.Context(), actor, id, name, data, clientIP(r), r.UserAgent())
		if err != nil {
			imageError(w, err)
			return
		}
		if r.Method == "DELETE" {
			w.WriteHeader(204)
			return
		}
		jsonResponse(w, 200, map[string]any{"data": x})
	}
}
