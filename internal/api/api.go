package api

import (
	"context"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"log/slog"
	"net"
	"net/http"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

//go:embed routes.json
var manifest []byte

type Route struct {
	Method      string `json:"method"`
	Path        string `json:"path"`
	Auth        bool   `json:"auth"`
	Implemented bool   `json:"implemented"`
}

func Routes() []Route {
	var routes []Route
	if err := json.Unmarshal(manifest, &routes); err != nil {
		panic(err)
	}
	return routes
}

type ownerKey struct{}
type localActorKey struct{}

// WithLocalActor is called only by the validated local-only server middleware.
func WithLocalActor(r *http.Request, id int64) *http.Request {
	return r.WithContext(context.WithValue(r.Context(), localActorKey{}, id))
}
func localActor(r *http.Request) int64 {
	id, _ := r.Context().Value(localActorKey{}).(int64)
	return id
}

func New(repo store.Repository, fontResources ...fs.FS) http.Handler {
	var fonts fs.FS
	if len(fontResources) > 0 {
		fonts = fontResources[0]
	}
	mux := http.NewServeMux()
	limiter := &loginLimiter{windows: make(map[string]loginWindow)}
	for _, route := range Routes() {
		var h http.HandlerFunc
		switch route.Method + " " + route.Path {
		case "POST /user/{model}/avatar":
			h = profileImageHandler(repo, true)
		case "POST /vendor/{model}/logo", "DELETE /vendor/{model}/logo":
			h = profileImageHandler(repo, false)
		case "GET /image/{thumb}/{hash}":
			h = imageReadHandler(repo, false)
		case "POST /image", "POST /image/item/{model}", "POST /image/store/{model}", "POST /image/warehouse/{model}", "POST /image/category/{model}", "PATCH /image/item/{model}/image/{image}/alt", "PATCH /image/store/{model}/image/{image}/alt", "PATCH /image/warehouse/{model}/image/{image}/alt", "PATCH /image/category/{model}/image/{image}/alt", "POST /image/item/{model}/image/reorder", "POST /image/store/{model}/image/reorder", "POST /image/warehouse/{model}/image/reorder", "POST /image/category/{model}/image/reorder", "DELETE /image/item/{model}/image/{image}", "DELETE /image/store/{model}/image/{image}", "DELETE /image/warehouse/{model}/image/{image}", "DELETE /image/category/{model}/image/{image}":
			h = imageHandler(repo, route.Path)
		case "GET /search":
			h = searchHandler(repo)
		case "GET /trash/counts", "GET /trash/{section}", "POST /trash/{section}/restore", "POST /trash/{section}/purge":
			h = trashHandler(repo, route.Path)
		case "GET /audit-log", "GET /audit-log/stats", "GET /audit-log/partial-summary", "GET /audit-log/balance":
			h = auditHandler(repo, route.Path)
		case "GET /health":
			h = func(w http.ResponseWriter, r *http.Request) {
				jsonResponse(w, 200, map[string]string{"status": "ok", "version": "1.0.0"})
			}
		case "POST /login":
			h = loginHandler(repo, limiter)
		case "POST /logout":
			h = logoutHandler(repo)
		case "GET /unit", "GET /unit/{model}", "POST /unit", "PUT /unit/{model}", "DELETE /unit/{model}":
			h = unitHandler(repo, route.Method)
		case "GET /property-group", "GET /property-group/{model}", "POST /property-group", "PUT /property-group/{model}", "DELETE /property-group/{model}", "GET /property-group/all":
			h = groupHandler(repo, route.Path == "/property-group/all")
		case "GET /dictionary", "GET /dictionary/all", "GET /dictionary/{model}", "POST /dictionary", "PUT /dictionary/{model}", "DELETE /dictionary/{model}", "GET /dictionary/{model}/values", "POST /dictionary/{model}/values", "PUT /dictionary/{model}/values/{value}", "DELETE /dictionary/{model}/values/{value}":
			h = dictionaryHandler(repo, route.Path)
		case "GET /property", "GET /property/all", "GET /property/{model}", "POST /property", "PUT /property/{model}", "DELETE /property/{model}":
			h = propertyHandler(repo, route.Path == "/property/all")
		case "GET /user", "GET /user/all", "GET /user/{model}", "POST /user", "PUT /user/{model}", "DELETE /user/{model}":
			h = userHandler(repo, route.Path == "/user/all")
		case "GET /warehouse", "GET /warehouse/all", "GET /warehouse/{model}", "POST /warehouse", "PUT /warehouse/{model}", "DELETE /warehouse/{model}":
			h = warehouseHandler(repo, route.Path == "/warehouse/all")
		case "GET /access", "GET /access/warehouse/{model}", "POST /access", "PUT /access/{model}", "DELETE /access/{model}":
			h = grantHandler(repo)
		case "GET /vendor", "GET /vendor/all", "GET /vendor/{model}", "POST /vendor", "PUT /vendor/{model}", "DELETE /vendor/{model}":
			h = vendorHandler(repo, route.Path == "/vendor/all")
		case "GET /category/{model}/properties":
			h = categoryPropertiesHandler(repo)
		case "GET /category", "GET /category/all", "GET /category/{model}", "POST /category", "PUT /category/{model}", "DELETE /category/{model}":
			h = categoryHandler(repo, route.Path == "/category/all")
		case "GET /store", "GET /store/all", "GET /store/{model}", "POST /store", "PUT /store/{model}", "DELETE /store/{model}":
			h = storageHandler(repo, route.Path == "/store/all")
		case "GET /label-list", "GET /label-list/all", "GET /label-list/{model}", "POST /label-list", "POST /label-list/blank", "PUT /label-list/{model}", "DELETE /label-list/{model}", "POST /label-list/{labelList}/item/{item}", "DELETE /label-list/{labelList}/item/{item}", "POST /label-list/{labelList}/store/{store}", "DELETE /label-list/{labelList}/store/{store}":
			h = labelListHandler(repo, route.Path)
		case "GET /label-preset", "GET /label-preset/{model}", "POST /label-preset", "PUT /label-preset/{model}", "DELETE /label-preset/{model}":
			h = labelPresetHandler(repo)
		case "POST /label/generate", "GET /label-list/{labelList}/generate", "GET /code/orphans/preview":
			h = labelPDFHandler(repo, route.Path, fonts)
		case "GET /code/search":
			h = codeSearchHandler(repo)
		case "GET /code":
			h = codeUUIDHandler
		case "GET /code/orphans", "DELETE /code/orphans":
			h = orphanCodesHandler(repo)
		case "GET /code/conflicts":
			h = codeConflictsHandler(repo)
		case "GET /item", "GET /item/{model}":
			h = itemReadHandler(repo)
		case "GET /stock-operation", "GET /stock-operation/{model}", "GET /stock-operation/summary", "GET /item/{model}/movements":
			h = movementReadHandler(repo, route.Path)
		case "POST /item", "PUT /item/{model}", "DELETE /item/{model}":
			h = itemWriteHandler(repo)
		case "POST /stock-operation/{model}/reverse":
			h = reverseOperationHandler(repo)
		case "POST /operation/correction":
			h = correctionHandler(repo)
		case "GET /store/{model}/contents", "GET /store/{model}/contents/items", "GET /warehouse/{model}/contents":
			h = contentsHandler(repo, route.Path)
		case "POST /operation":
			h = operationHandler(repo)
		case "GET /option", "PUT /option":
			h = optionsHandler(repo)
		case "GET /unit/all":
			h = func(w http.ResponseWriter, r *http.Request) {
				owner := r.Context().Value(ownerKey{}).(int64)
				units, err := repo.Units(r.Context(), owner)
				if err != nil {
					internalError(w, err)
					return
				}
				if units == nil {
					units = make([]store.Unit, 0)
				}
				jsonResponse(w, 200, map[string]any{"data": units})
			}
		default:
			h = func(w http.ResponseWriter, r *http.Request) {
				jsonResponse(w, 501, map[string]string{"message": "Go endpoint not yet migrated"})
			}
		}
		if route.Auth {
			h = authenticated(repo, h)
		}
		mux.HandleFunc(route.Method+" "+route.Path, h)
	}
	mux.HandleFunc("GET /files/images/src/{filename}", imageReadHandler(repo, true))
	return mux
}

func authenticated(repo store.Repository, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if id := localActor(r); id > 0 {
			next(w, r.WithContext(context.WithValue(r.Context(), ownerKey{}, id)))
			return
		}
		header := r.Header.Get("Authorization")
		token, ok := strings.CutPrefix(header, "Bearer ")
		token = strings.TrimSpace(token)
		if !ok || token == "" {
			unauthorized(w)
			return
		}
		if repo == nil {
			internalError(w, errors.New("repository unavailable"))
			return
		}
		ip, _, _ := net.SplitHostPort(r.RemoteAddr)
		owner, err := repo.Authenticate(r.Context(), token, ip, r.UserAgent())
		if errors.Is(err, store.ErrUnauthorized) {
			unauthorized(w)
			return
		}
		if err != nil {
			internalError(w, err)
			return
		}
		if owner <= 0 {
			unauthorized(w)
			return
		}
		next(w, r.WithContext(context.WithValue(r.Context(), ownerKey{}, owner)))
	}
}
func unauthorized(w http.ResponseWriter) {
	jsonResponse(w, 401, map[string]string{"message": "Необходима авторизация"})
}
func internalError(w http.ResponseWriter, err error) {
	// Do not return or log driver errors containing query arguments or DSNs.
	slog.Error("request failed", "error_type", fmt.Sprintf("%T", err))
	jsonResponse(w, 500, map[string]string{"message": "Server Error"})
}
func jsonResponse(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(value)
}
