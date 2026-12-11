package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"io/fs"
	"log/slog"
	"net"
	"net/http"
	"net/mail"
	"os"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/api"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/consolelog"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/s3store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/systemadmin"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/webui"
)

var releaseBuild bool

func fatal(msg string, args ...any) { slog.Error(msg, args...); os.Exit(1) }
func defaultConfigPath() (string, error) {
	exe, e := os.Executable()
	if e != nil {
		return "", e
	}
	target := filepath.Join(filepath.Dir(exe), "config.json")
	if !releaseBuild {
	if cwd, e := os.Getwd(); e == nil {
		if _, e = os.Stat(filepath.Join(cwd, "go.mod")); e == nil {
			rel, e := filepath.Rel(cwd, exe)
			if e != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(os.PathSeparator)) {
				target = filepath.Join(cwd, "config.json")
			}
		}
	}
	}
	return target, nil
}

// Use a real local address rather than a wildcard when opening a browser.
func browserURL(address string) string {
	host, port, err := net.SplitHostPort(address)
	if err != nil {
		return ""
	}
	switch host {
	case "", "0.0.0.0":
		host = "127.0.0.1"
	case "::":
		host = "::1"
	}
	return "http://" + net.JoinHostPort(host, port) + "/"
}

func main() {
	consolelog.Setup(true)
	configPath := flag.String("config", "", "path to config.json (default: project root or beside executable)")
	initSQLite := flag.Bool("init-sqlite", false, "initialize SQLite schema then exit")
	initPostgres := flag.Bool("init-postgres", false, "initialize PostgreSQL schema then exit")
	bootstrap := flag.Bool("bootstrap-user", false, "create first local database user; read password from stdin, then exit")
	name := flag.String("name", "", "initial user name")
	email := flag.String("email", "", "initial user email")
	registerPlatformFlags()
	flag.Parse()
	if *configPath == "" {
		p, e := defaultConfigPath()
		if e != nil {
			fatal("cannot locate configuration")
		}
		*configPath = p
	}
	if e := runPlatform(*configPath, *bootstrap || *initSQLite || *initPostgres, func(ctx context.Context, ready func(string), desktop bool) error {
		return run(ctx, ready, desktop, *configPath, *initSQLite, *initPostgres, *bootstrap, *name, *email)
	}); e != nil {
		fatal("HomeStore stopped", "error", e.Error())
	}
}

func run(ctx context.Context, ready func(string), desktop bool, configPath string, initSQLite, initPostgres, bootstrap bool, name, email string) error {
	cfg, e := appconfig.Open(configPath)
	if e != nil {
		return fmt.Errorf("cannot load configuration: %w", e)
	}
	c := cfg.Get()
	consolelog.SetColors(c.ConsoleColors && !desktop)
	slog.Info("Configuration loaded", "path", cfg.Base())
	if initSQLite && c.Database.Driver != "sqlite" {
		return errors.New("SQLite is required for -init-sqlite")
	}
	if initPostgres && c.Database.Driver != "postgres" {
		return errors.New("PostgreSQL is required for -init-postgres")
	}
	dsn, e := c.DSN(cfg.Base())
	if e != nil {
		return errors.New("cannot prepare database connection")
	}
	connectCtx, cancel := context.WithTimeout(ctx, 10*time.Second)
	db, e := sqlstore.Open(connectCtx, store.Dialect(c.Database.Driver), dsn)
	cancel()
	if e != nil {
		return fmt.Errorf("database connection failed; check config.json (%T)", e)
	}
	defer db.Close()
	if c.Database.Driver == "sqlite" {
		if e = db.MigrateSQLite(ctx); e != nil {
			return fmt.Errorf("SQLite migration failed (%T)", e)
		}
		slog.Info("SQLite schema ready", "success", true)
	} else if c.Database.Driver == "postgres" {
		if e = db.MigratePostgres(ctx); e != nil {
			return fmt.Errorf("PostgreSQL migration failed: %w", e)
		}
		slog.Info("PostgreSQL 19 schema ready", "success", true)
		if installed, err := db.PostgresHunspell(ctx); err != nil || !installed {
			slog.Warn("Original PostgreSQL Hunspell dictionary unavailable; search uses available Russian stemming or literal matching")
		}
	}
	if initSQLite || initPostgres {
		return nil
	}
	if bootstrap {
		n, addr := strings.TrimSpace(name), strings.TrimSpace(email)
		if a, e := mail.ParseAddress(addr); n == "" || utf8.RuneCountInString(n) > 255 || utf8.RuneCountInString(addr) > 255 || e != nil || a.Address != addr {
			return errors.New("valid -name and -email required")
		}
		slog.Info("Read initial password from stdin (terminal input is visible)")
		line, e := bufio.NewReader(os.Stdin).ReadString('\n')
		if e != nil && len(line) == 0 {
			return errors.New("password input required")
		}
		password := strings.TrimRight(line, "\r\n")
		if utf8.RuneCountInString(password) < 6 || len(password) > 72 {
			return errors.New("password must be at least 6 characters and at most 72 bytes")
		}
		u, e := db.BootstrapUser(ctx, store.UserPatch{Name: &n, Email: &addr, Password: &password})
		if e != nil {
			return fmt.Errorf("cannot create initial user (%T)", e)
		}
		c.AdminUserID = u.ID
		if e = cfg.Save(c); e != nil {
			return errors.New("user created but administrator configuration could not be saved")
		}
		slog.Info("Initial user created", "id", u.ID, "success", true)
		return nil
	}
	var blobs media.Blobs
	if c.Images.Type == "s3" {
		client, e := s3store.FromConfig(c, c.Images.S3ID)
		if e != nil {
			return errors.New("invalid image S3 configuration")
		}
		blobs = media.S3Blobs{Client: client}
	} else {
		local, e := media.OpenLocal(appconfig.Resolve(cfg.Base(), c.Images.Path))
		if e != nil {
			return errors.New("cannot open image storage")
		}
		defer local.Close()
		blobs = local
	}
	db.SetBlobs(blobs)
	if e = systemadmin.Initialize(ctx, cfg, db); e != nil {
		return fmt.Errorf("cannot initialize system administrator: %w", e)
	}
	if c.SingleUserMode {
		slog.Info("Single-user mode active", "user_id", cfg.Get().AdminUserID, "success", true)
		if !c.LoopbackOnly() {
			slog.Warn("Network listener in single-user mode; all reachable clients have full passwordless access")
		}
	}
	if cfg.Get().AdminUserID == 0 {
		slog.Warn("No initial account; run with -bootstrap-user -name NAME -email EMAIL before signing in")
	}
	// Frontend is an installation resource, not part of the selected database.
	// Resolve beside the executable (or in the project root for GoLand).
	installation, err := defaultConfigPath()
	if err != nil {
		return fmt.Errorf("cannot locate frontend: %w", err)
	}
	frontend := filepath.Join(filepath.Dir(installation), "data", "frontend")
	var assets fs.FS
	root, err := os.OpenRoot(frontend)
	if err == nil {
		defer root.Close()
		assets = root.FS()
	} else if !errors.Is(err, os.ErrNotExist) {
		return fmt.Errorf("cannot open frontend: %w", err)
	}
	// Fonts are installation resources, independent of the database/config path.
	fontDir := filepath.Join(filepath.Dir(installation), "data", "fonts")
	fontRoot, fontErr := os.OpenRoot(fontDir)
	if errors.Is(fontErr, os.ErrNotExist) && !releaseBuild {
		// GoLand and direct builds in a source checkout can use the original assets.
		if _, statErr := os.Stat(filepath.Join(filepath.Dir(installation), "go.mod")); statErr == nil {
			fontDir = filepath.Join(filepath.Dir(installation), "resources", "fonts")
			fontRoot, fontErr = os.OpenRoot(fontDir)
		}
	}
	var fontAssets fs.FS
	if fontErr == nil {
		defer fontRoot.Close()
		fontAssets = fontRoot.FS()
		slog.Info("PDF font resources available", "path", fontDir)
	} else {
		slog.Warn("PDF font resources unavailable; text labels disabled", "path", fontDir)
	}
	handler := systemadmin.New(cfg, db, blobs, api.New(db, fontAssets))
	srv := &http.Server{Addr: c.Listen, Handler: webui.Handler(handler, assets), ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 30 * time.Second, WriteTimeout: 30 * time.Second, IdleTimeout: 60 * time.Second, MaxHeaderBytes: 1 << 20}
	if webui.Ready(assets) {
		slog.Info("Frontend available", "path", frontend, "success", true)
	} else {
		slog.Warn("Frontend unavailable; API-only mode", "path", frontend)
	}
	if err := ctx.Err(); err != nil {
		return nil
	}
	listener, err := net.Listen("tcp", c.Listen)
	if err != nil {
		return fmt.Errorf("HTTP listener: %w", err)
	}
	defer listener.Close()
	slog.Info("HomeStore HTTP server starting", "address", c.Listen)
	done := make(chan error, 1)
	go func() { done <- srv.Serve(listener) }()
	ready(browserURL(c.Listen))
	select {
	case err = <-done:
		if !errors.Is(err, http.ErrServerClosed) {
			return fmt.Errorf("HTTP server failed: %w", err)
		}
	case <-ctx.Done():
		shutdown, cancel := context.WithTimeout(context.Background(), 25*time.Second)
		defer cancel()
		if err = srv.Shutdown(shutdown); err != nil {
			_ = srv.Close()
			<-done
			return fmt.Errorf("HTTP shutdown: %w", err)
		}
		<-done
	}
	slog.Info("HomeStore stopped", "success", true)
	return nil
}
