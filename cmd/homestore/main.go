package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net/http"
	"net/mail"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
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

func fatal(msg string, args ...any) { slog.Error(msg, args...); os.Exit(1) }
func defaultConfigPath() (string, error) {
	exe, e := os.Executable()
	if e != nil {
		return "", e
	}
	target := filepath.Join(filepath.Dir(exe), "config.json")
	if cwd, e := os.Getwd(); e == nil {
		if _, e = os.Stat(filepath.Join(cwd, "go.mod")); e == nil {
			rel, e := filepath.Rel(cwd, exe)
			if e != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(os.PathSeparator)) {
				target = filepath.Join(cwd, "config.json")
			}
		}
	}
	return target, nil
}
func main() {
	consolelog.Setup(true)
	configPath := flag.String("config", "", "path to config.json (default: project root or beside executable)")
	initSQLite := flag.Bool("init-sqlite", false, "initialize SQLite schema then exit")
	bootstrap := flag.Bool("bootstrap-user", false, "create first local SQLite user; read password from stdin, then exit")
	name := flag.String("name", "", "initial user name")
	email := flag.String("email", "", "initial user email")
	flag.Parse()
	if *configPath == "" {
		p, e := defaultConfigPath()
		if e != nil {
			fatal("cannot locate configuration")
		}
		*configPath = p
	}
	cfg, e := appconfig.Open(*configPath)
	if e != nil {
		fatal("cannot load configuration", "error", e.Error())
	}
	c := cfg.Get()
	consolelog.Setup(c.ConsoleColors)
	slog.Info("Configuration loaded", "path", cfg.Base())
	if (*bootstrap || *initSQLite) && c.Database.Driver != "sqlite" {
		fatal("SQLite is required for this command")
	}
	dsn, e := c.DSN(cfg.Base())
	if e != nil {
		fatal("cannot prepare database connection")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	db, e := sqlstore.Open(ctx, store.Dialect(c.Database.Driver), dsn)
	cancel()
	if e != nil {
		fatal("database connection failed; check config.json", "error_type", fmt.Sprintf("%T", e))
	}
	defer db.Close()
	if c.Database.Driver == "sqlite" {
		if e = db.MigrateSQLite(context.Background()); e != nil {
			fatal("SQLite migration failed", "error_type", fmt.Sprintf("%T", e))
		}
		slog.Info("SQLite schema ready", "success", true)
	}
	if *initSQLite {
		return
	}
	if *bootstrap {
		n, addr := strings.TrimSpace(*name), strings.TrimSpace(*email)
		if a, e := mail.ParseAddress(addr); n == "" || utf8.RuneCountInString(n) > 255 || utf8.RuneCountInString(addr) > 255 || e != nil || a.Address != addr {
			fatal("valid -name and -email required")
		}
		slog.Info("Read initial password from stdin (terminal input is visible)")
		line, e := bufio.NewReader(os.Stdin).ReadString('\n')
		if e != nil && len(line) == 0 {
			fatal("password input required")
		}
		password := strings.TrimRight(line, "\r\n")
		if utf8.RuneCountInString(password) < 6 || len(password) > 72 {
			fatal("password must be at least 6 characters and at most 72 bytes")
		}
		u, e := db.BootstrapUser(context.Background(), store.UserPatch{Name: &n, Email: &addr, Password: &password})
		if e != nil {
			fatal("cannot create initial user", "error_type", fmt.Sprintf("%T", e))
		}
		c.AdminUserID = u.ID
		if e = cfg.Save(c); e != nil {
			fatal("user created but administrator configuration could not be saved")
		}
		slog.Info("Initial user created", "id", u.ID, "success", true)
		return
	}
	var blobs media.Blobs
	if c.Images.Type == "s3" {
		client, e := s3store.FromConfig(c, c.Images.S3ID)
		if e != nil {
			fatal("invalid image S3 configuration")
		}
		blobs = media.S3Blobs{Client: client}
	} else {
		local, e := media.OpenLocal(appconfig.Resolve(cfg.Base(), c.Images.Path))
		if e != nil {
			fatal("cannot open image storage")
		}
		defer local.Close()
		blobs = local
	}
	db.SetBlobs(blobs)
	if e = systemadmin.Initialize(context.Background(), cfg, db); e != nil {
		fatal("cannot initialize system administrator", "error", e.Error())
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
	handler := systemadmin.New(cfg, db, blobs, api.New(db))
	srv := &http.Server{Addr: c.Listen, Handler: webui.Handler(handler, webui.Assets()), ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 30 * time.Second, WriteTimeout: 30 * time.Second, IdleTimeout: 60 * time.Second, MaxHeaderBytes: 1 << 20}
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	go func() {
		<-ctx.Done()
		shutdown, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		_ = srv.Shutdown(shutdown)
	}()
	if webui.Ready() {
		slog.Info("Embedded frontend available: true", "success", true)
	} else {
		slog.Warn("Embedded frontend available: false")
	}
	slog.Info("HomeStore HTTP server starting", "address", c.Listen)
	if e = srv.ListenAndServe(); e != nil && !errors.Is(e, http.ErrServerClosed) {
		fatal("HTTP server failed", "error", e.Error())
	}
}
