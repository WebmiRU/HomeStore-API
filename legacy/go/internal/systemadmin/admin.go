// Package systemadmin handles host settings and full-instance backups.
// These routes are separate from the legacy API contract.
package systemadmin

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/api"
	"io"
	"log/slog"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/backup"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/s3store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
	"github.com/google/uuid"
)

type Admin struct {
	config *appconfig.File
	active appconfig.Config
	db     *sqlstore.DB
	blobs  media.Blobs
	next   http.Handler
	mu     sync.RWMutex
}

func Initialize(ctx context.Context, f *appconfig.File, db *sqlstore.DB) error {
	c := f.Get()
	if c.AdminUserID != 0 {
		if _, e := db.User(ctx, c.AdminUserID); e != nil {
			return errors.New("configured administrator does not exist in this database; set admin_user_id to the intended active account")
		}
		return nil
	}
	e := db.SQL.QueryRowContext(ctx, "SELECT id FROM \"user\" WHERE deleted_at IS NULL ORDER BY id LIMIT 1").Scan(&c.AdminUserID)
	if errors.Is(e, sql.ErrNoRows) {
		if !c.SingleUserMode {
			return nil
		}
		c.AdminUserID, e = db.SeedLocalUser(ctx)
	}
	if e != nil {
		return e
	}
	return f.Save(c)
}
func New(f *appconfig.File, db *sqlstore.DB, blobs media.Blobs, next http.Handler) http.Handler {
	return &Admin{config: f, active: f.Get(), db: db, blobs: blobs, next: next}
}
func reply(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}
func fail(w http.ResponseWriter, status int, msg string) {
	reply(w, status, map[string]string{"message": msg})
}
func decode(w http.ResponseWriter, r *http.Request, v any) error {
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 1<<20))
	d.DisallowUnknownFields()
	if e := d.Decode(v); e != nil {
		return e
	}
	var extra any
	if e := d.Decode(&extra); e != io.EOF {
		return errors.New("invalid request")
	}
	return nil
}
func (a *Admin) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if a.active.SingleUserMode {
		if !localRequest(r, a.active.LoopbackOnly()) {
			fail(w, 403, "Request not permitted by the listener or same-origin policy")
			return
		}
	}
	if !strings.HasPrefix(r.URL.Path, "/system/") {
		a.mu.RLock()
		defer a.mu.RUnlock()
		if a.active.SingleUserMode {
			if a.active.AdminUserID <= 0 {
				fail(w, 503, "Local account unavailable")
				return
			}
			w.Header().Set("Cache-Control", "no-store")
			switch {
			case r.URL.Path == "/login" && r.Method == "POST":
				fail(w, 409, "Single-user mode does not require login")
				return
			case r.URL.Path == "/logout" && r.Method == "POST":
				w.WriteHeader(204)
				return
			}
			r = api.WithLocalActor(r, a.active.AdminUserID)
		}
		a.next.ServeHTTP(w, r)
		return
	}
	// Restore, backup, configuration writes and regular API requests cannot overlap.
	a.mu.Lock()
	defer a.mu.Unlock()
	w.Header().Set("Cache-Control", "no-store")
	host, _, _ := net.SplitHostPort(r.RemoteAddr)
	if r.URL.Path == "/system/session" && r.Method == "GET" {
		if !a.active.SingleUserMode {
			reply(w, 200, map[string]any{"single_user_mode": false})
			return
		}
		u, e := a.db.User(r.Context(), a.active.AdminUserID)
		if e != nil {
			fail(w, 503, "Local account unavailable")
			return
		}
		reply(w, 200, map[string]any{"single_user_mode": true, "user": u})
		return
	}
	// Passwordless LAN access has already passed the listener and origin guard.
	if !a.active.SingleUserMode && r.TLS == nil && !thisComputer(host) {
		fail(w, 403, "System administration requires the server computer or HTTPS")
		return
	}
	actor := a.active.AdminUserID
	if !a.active.SingleUserMode {
		token, ok := strings.CutPrefix(r.Header.Get("Authorization"), "Bearer ")
		if !ok || strings.TrimSpace(token) == "" {
			fail(w, 401, "Authentication required")
			return
		}
		var e error
		actor, e = a.db.Authenticate(r.Context(), token, host, r.UserAgent())
		if e != nil {
			if errors.Is(e, store.ErrUnauthorized) {
				fail(w, 401, "Authentication required")
			} else {
				fail(w, 500, "Authentication failed")
			}
			return
		}
	}
	c := a.config.Get()
	allowed := actor > 0 && actor == a.active.AdminUserID
	if r.URL.Path == "/system/access" && r.Method == "GET" {
		reply(w, 200, map[string]bool{"allowed": allowed})
		return
	}
	if !allowed {
		fail(w, 403, "Administrator access required")
		return
	}
	// Large archives need longer deadlines than normal inventory requests.
	rc := http.NewResponseController(w)
	_ = rc.SetReadDeadline(time.Now().Add(20 * time.Minute))
	_ = rc.SetWriteDeadline(time.Now().Add(20 * time.Minute))
	switch {
	case r.URL.Path == "/system/settings" && r.Method == "GET":
		a.settings(w)
	case r.URL.Path == "/system/settings" && r.Method == "PUT":
		a.saveSettings(w, r, c)
	case r.URL.Path == "/system/backups" && r.Method == "GET":
		a.list(w, r, c)
	case r.URL.Path == "/system/backups" && r.Method == "POST":
		a.create(w, r, c)
	case r.URL.Path == "/system/backups/restore" && r.Method == "POST":
		a.restore(w, r, c)
	case strings.HasPrefix(r.URL.Path, "/system/backups/") && r.Method == "GET":
		a.download(w, r, c, strings.TrimPrefix(r.URL.Path, "/system/backups/"))
	default:
		fail(w, 404, "Unknown system endpoint")
	}
}
func imageProfile(c appconfig.Config) appconfig.S3 {
	for _, s := range c.S3 {
		if s.ID == c.Images.S3ID {
			return s
		}
	}
	return appconfig.S3{}
}
func (a *Admin) dataPending(c appconfig.Config) bool {
	return c.Database != a.active.Database || c.Images != a.active.Images || (c.Images.Type == "s3" && imageProfile(c) != imageProfile(a.active))
}
func (a *Admin) settings(w http.ResponseWriter) {
	c := a.config.Get()
	reply(w, 200, map[string]any{"config": c.Redacted(), "restart_required": a.dataPending(c) || c.Listen != a.active.Listen || c.ConsoleColors != a.active.ConsoleColors || c.SingleUserMode != a.active.SingleUserMode, "active_driver": a.active.Database.Driver, "active_single_user_mode": a.active.SingleUserMode})
}
func (a *Admin) saveSettings(w http.ResponseWriter, r *http.Request, old appconfig.Config) {
	var c appconfig.Config
	if e := decode(w, r, &c); e != nil {
		fail(w, 400, "Invalid configuration JSON")
		return
	}
	c.AdminUserID = old.AdminUserID
	c.MergeSecrets(old)
	if !sameDatabase(c.Database, a.active.Database) {
		c.AdminUserID = 0
	} else {
		c.AdminUserID = a.active.AdminUserID
	}
	if e := c.Validate(); e != nil {
		fail(w, 422, e.Error())
		return
	}
	if c.SingleUserMode != a.active.SingleUserMode {
		if !sameDatabase(c.Database, a.active.Database) {
			fail(w, 422, "Change the operating mode and database separately")
			return
		}
		if !c.SingleUserMode {
			ready, e := a.db.UserHasPassword(r.Context(), a.active.AdminUserID)
			if e != nil {
				fail(w, 500, "Cannot check administrator credentials")
				return
			}
			if !ready {
				fail(w, 422, "Set a password in your user profile before enabling multi-user mode")
				return
			}
		}
	}
	for _, s := range c.S3 {
		if _, e := s3store.New(s); e != nil {
			fail(w, 422, "Invalid S3 settings")
			return
		}
	}
	if c.Database.Driver == "postgres" && c.Database != a.active.Database {
		dsn, e := c.DSN(a.config.Base())
		if e != nil {
			fail(w, 422, "Invalid PostgreSQL connection")
			return
		}
		ctx, cancel := context.WithTimeout(r.Context(), 10*time.Second)
		defer cancel()
		db, e := sqlstore.Open(ctx, store.Postgres, dsn)
		if e != nil {
			fail(w, 422, "PostgreSQL connection failed")
			return
		}
		defer db.Close()
		var count int64
		if e = db.SQL.QueryRowContext(ctx, "SELECT count(*) FROM \"user\"").Scan(&count); e != nil {
			fail(w, 422, "PostgreSQL database needs the HomeStore schema")
			return
		}
	}
	// Configuration changes never move or delete the current database.
	// The image storage selection is explicit; existing objects must already
	// be available at the target (or transferred using a full archive).
	if e := a.config.Save(c); e != nil {
		fail(w, 500, "Cannot save configuration")
		return
	}
	slog.Info("System configuration saved", "success", true)
	a.settings(w)
}

var backupName = regexp.MustCompile("^homestore-[0-9]{8}T[0-9]{6}Z-[a-f0-9-]{36}\\.zip$")

func (a *Admin) dir(c appconfig.Config) string {
	return appconfig.Resolve(a.config.Base(), c.Backup.Path)
}

type entry struct {
	Name     string    `json:"name"`
	Size     int64     `json:"size"`
	Modified time.Time `json:"modified"`
}

func (a *Admin) list(w http.ResponseWriter, r *http.Request, c appconfig.Config) {
	out := []entry{}
	if c.Backup.Type == "s3" {
		cl, e := s3store.FromConfig(c, c.Backup.S3ID)
		if e != nil {
			fail(w, 422, "Invalid backup storage")
			return
		}
		list, e := cl.ListBackups(r.Context())
		if e != nil {
			fail(w, 502, "Cannot list S3 backups: "+e.Error())
			return
		}
		for _, v := range list {
			n := strings.TrimPrefix(v.Key, "backups/")
			if backupName.MatchString(n) {
				out = append(out, entry{n, v.Size, v.Modified})
			}
		}
	} else {
		files, e := os.ReadDir(a.dir(c))
		if e != nil && !errors.Is(e, os.ErrNotExist) {
			fail(w, 500, "Cannot list local backups")
			return
		}
		for _, f := range files {
			if !backupName.MatchString(f.Name()) || f.Type()&os.ModeSymlink != 0 {
				continue
			}
			i, e := f.Info()
			if e == nil && i.Mode().IsRegular() {
				out = append(out, entry{f.Name(), i.Size(), i.ModTime()})
			}
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name > out[j].Name })
	reply(w, 200, out)
}
func (a *Admin) download(w http.ResponseWriter, r *http.Request, c appconfig.Config, name string) {
	if !backupName.MatchString(name) {
		fail(w, 404, "Backup not found")
		return
	}
	var src io.ReadCloser
	var size int64
	var e error
	if c.Backup.Type == "s3" {
		cl, err := s3store.FromConfig(c, c.Backup.S3ID)
		if err != nil {
			fail(w, 422, "Invalid backup storage")
			return
		}
		src, size, e = cl.Open(r.Context(), "backups/"+name)
	} else {
		root, err := os.OpenRoot(a.dir(c))
		if err != nil {
			fail(w, 404, "Backup not found")
			return
		}
		defer root.Close()
		f, err := root.Open(name)
		if err == nil {
			info, err := f.Stat()
			if err != nil || !info.Mode().IsRegular() {
				f.Close()
				fail(w, 404, "Backup not found")
				return
			}
			src = f
			size = info.Size()
		}
		e = err
	}
	if e != nil {
		if errors.Is(e, os.ErrNotExist) {
			fail(w, 404, "Backup not found")
		} else {
			fail(w, 502, "Cannot read backup")
		}
		return
	}
	defer src.Close()
	w.Header().Set("Content-Type", "application/zip")
	w.Header().Set("Content-Disposition", "attachment; filename="+name)
	if size >= 0 {
		w.Header().Set("Content-Length", strconv.FormatInt(size, 10))
	}
	_, _ = io.Copy(w, src)
}

type limitedWriter struct {
	w io.Writer
	n int64
}

func (l *limitedWriter) Write(p []byte) (int, error) {
	if int64(len(p)) > l.n {
		return 0, errors.New("archive size limit exceeded")
	}
	n, e := l.w.Write(p)
	l.n -= int64(n)
	return n, e
}
func (a *Admin) create(w http.ResponseWriter, r *http.Request, c appconfig.Config) {
	if a.dataPending(c) || c.SingleUserMode != a.active.SingleUserMode {
		fail(w, 409, "Restart HomeStore before backing up a changed database/image configuration or mode")
		return
	}
	opt := backup.Options{IncludeImages: c.Backup.IncludeImages, IncludeConfig: c.Backup.IncludeConfig, IncludeDBCredentials: c.Backup.IncludeDBCredentials, IncludeS3Credentials: c.Backup.IncludeS3Credentials}
	if r.ContentLength != 0 {
		if e := decode(w, r, &opt); e != nil {
			fail(w, 400, "Invalid backup options")
			return
		}
	}
	name := "homestore-" + time.Now().UTC().Format("20060102T150405Z") + "-" + uuid.NewString() + ".zip"
	dir := ""
	if c.Backup.Type == "local" {
		dir = a.dir(c)
		if e := os.MkdirAll(dir, 0700); e != nil {
			fail(w, 500, "Cannot create backup directory")
			return
		}
	}
	f, e := os.CreateTemp(dir, ".homestore-backup-*.tmp")
	if e != nil {
		fail(w, 500, "Cannot create temporary archive")
		return
	}
	defer os.Remove(f.Name())
	defer f.Close()
	m, e := backup.Create(r.Context(), a.db.SQL, string(a.db.Dialect()), a.blobs, c, opt, &limitedWriter{w: f, n: backup.MaxArchive})
	if e != nil {
		fail(w, 422, "Backup failed: "+safeBackupError(e))
		return
	}
	if e = f.Sync(); e != nil {
		fail(w, 500, "Cannot sync backup")
		return
	}
	st, e := f.Stat()
	if e != nil {
		fail(w, 500, "Cannot inspect backup")
		return
	}
	if _, e = backup.Open(f, st.Size()); e != nil {
		fail(w, 422, "Backup validation failed")
		return
	}
	if c.Backup.Type == "s3" {
		cl, err := s3store.FromConfig(c, c.Backup.S3ID)
		if err != nil {
			fail(w, 422, "Invalid S3 storage")
			return
		}
		if e = cl.Put(r.Context(), "backups/"+name, f, st.Size(), "application/zip"); e != nil {
			fail(w, 502, "S3 backup upload failed: "+e.Error())
			return
		}
	} else {
		if e = f.Close(); e != nil {
			fail(w, 500, "Cannot close backup")
			return
		}
		if e = os.Rename(f.Name(), filepath.Join(dir, name)); e != nil {
			fail(w, 500, "Cannot publish backup")
			return
		}
	}
	slog.Info("Backup created", "name", name, "success", true)
	reply(w, 201, map[string]any{"name": name, "size": st.Size(), "manifest": m})
}
func safeBackupError(e error) string {
	// SQL driver errors may include application values. Keep raw wrapped
	// errors out of HTTP responses/logs; known validation failures are safe.
	if errors.Unwrap(e) != nil {
		return "database/schema operation failed"
	}
	s := e.Error()
	for _, prefix := range []string{"original image missing", "image checksum mismatch", "invalid original image", "image storage unavailable", "backup table exceeds", "archive size limit", "backup and destination schemas", "backup columns differ", "restored database has", "restore failed at table"} {
		if strings.HasPrefix(s, prefix) {
			return s
		}
	}
	return fmt.Sprintf("operation failed (%T)", e)
}
func restoredAdmin(ar *backup.Archive, want int64, requirePassword bool) (int64, error) {
	t := ar.Data["user"]
	id, deleted, password := -1, -1, -1
	for i, n := range t.Columns {
		if n == "id" {
			id = i
		}
		if n == "deleted_at" {
			deleted = i
		}
		if n == "password" {
			password = i
		}
	}
	if id < 0 || deleted < 0 {
		return 0, errors.New("invalid user table")
	}
	var first int64
	for _, row := range t.Rows {
		if row[id] == nil || row[deleted] != nil {
			continue
		}
		if requirePassword && (password < 0 || row[password] == nil || !sqlstore.ValidPasswordHash(*row[password])) {
			continue
		}
		n, e := strconv.ParseInt(*row[id], 10, 64)
		if e != nil || n <= 0 {
			continue
		}
		if n == want {
			return n, nil
		}
		if first == 0 || n < first {
			first = n
		}
	}
	if first == 0 {
		return 0, errors.New("backup contains no eligible active user for the current operating mode")
	}
	return first, nil
}
func (a *Admin) restore(w http.ResponseWriter, r *http.Request, c appconfig.Config) {
	if r.URL.Query().Get("confirm") != "replace" {
		fail(w, 400, "Explicit replacement confirmation required")
		return
	}
	if a.dataPending(c) || c.SingleUserMode != a.active.SingleUserMode {
		fail(w, 409, "Restart HomeStore before restoring into changed database/image storage or mode")
		return
	}
	// Accept a single ZIP as the HTTP request body, never unpack arbitrary paths.
	f, e := os.CreateTemp("", ".homestore-restore-*.zip")
	if e != nil {
		fail(w, 500, "Cannot stage restore")
		return
	}
	defer os.Remove(f.Name())
	defer f.Close()
	n, e := io.Copy(f, http.MaxBytesReader(w, r.Body, backup.MaxArchive))
	if e != nil {
		fail(w, 400, "Cannot read archive or size exceeds limit")
		return
	}
	ar, e := backup.Open(f, n)
	if e != nil {
		fail(w, 422, "Invalid or unsupported backup archive")
		return
	}
	desired := c
	restoreConfig := r.URL.Query().Get("restore_config") == "true" && ar.Config != nil
	if restoreConfig {
		desired = *ar.Config
		// Restore settings while keeping the active restore target, not a path or
		// database on the original machine. Never silently redirect restored data.
		desired.Database = c.Database
		desired.Images = c.Images
		// Authentication is a local security policy, not inherited from archives.
		desired.SingleUserMode = c.SingleUserMode
		// Never change the network exposure of an existing installation from an archive.
		if host, _, err := net.SplitHostPort(c.Listen); err == nil {
			if _, port, err := net.SplitHostPort(desired.Listen); err == nil {
				desired.Listen = net.JoinHostPort(host, port)
			}
		}
		desired.MergeSecrets(c)
		if c.Images.Type == "s3" {
			found := false
			for i, s := range desired.S3 {
				if s.ID == c.Images.S3ID {
					desired.S3[i] = imageProfile(c)
					found = true
					break
				}
			}
			if !found {
				desired.S3 = append(desired.S3, imageProfile(c))
			}
		}
		if e = desired.Validate(); e != nil {
			fail(w, 422, "Archived configuration requires missing credentials; restore data only or configure the S3 stores first")
			return
		}
	}
	desired.AdminUserID, e = restoredAdmin(ar, desired.AdminUserID, !a.active.SingleUserMode)
	if e != nil {
		fail(w, 422, e.Error())
		return
	}
	if !reflect.DeepEqual(desired, c) {
		if e = desired.Validate(); e != nil {
			fail(w, 422, "Invalid restored settings")
			return
		}
	}
	if e = backup.Restore(r.Context(), a.db.SQL, string(a.db.Dialect()), a.blobs, ar); e != nil {
		fail(w, 422, "Restore failed; database rolled back: "+safeBackupError(e))
		return
	}
	configSaved := true
	if !reflect.DeepEqual(desired, c) {
		if e = a.config.Save(desired); e != nil {
			configSaved = false
			slog.Error("Data restored but configuration could not be saved")
		}
	}
	a.active.AdminUserID = desired.AdminUserID
	slog.Info("Backup restored", "success", true)
	reply(w, 200, map[string]any{"data_restored": true, "config_restored": restoreConfig && configSaved, "config_saved": configSaved, "reauthenticate": !a.active.SingleUserMode, "restart_required": desired.Listen != a.active.Listen || desired.ConsoleColors != a.active.ConsoleColors})
}
