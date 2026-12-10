// Package appconfig persists host settings independently of the database.
package appconfig

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/url"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
)

type Postgres struct {
	Host     string `json:"host"`
	Port     int    `json:"port"`
	Database string `json:"database"`
	User     string `json:"user"`
	Password string `json:"password"`
	SSLMode  string `json:"ssl_mode"`
}
type Database struct {
	Driver     string   `json:"driver"`
	SQLitePath string   `json:"sqlite_path"`
	Postgres   Postgres `json:"postgres"`
}
type S3 struct {
	ID        string `json:"id"`
	Name      string `json:"name"`
	Endpoint  string `json:"endpoint"`
	Region    string `json:"region"`
	Bucket    string `json:"bucket"`
	AccessKey string `json:"access_key"`
	SecretKey string `json:"secret_key"`
	PathStyle bool   `json:"path_style"`
}
type Location struct {
	Type string `json:"type"`
	Path string `json:"path"`
	S3ID string `json:"s3_id"`
}
type Backup struct {
	Location
	IncludeImages        bool `json:"include_images"`
	IncludeConfig        bool `json:"include_config"`
	IncludeDBCredentials bool `json:"include_db_credentials"`
	IncludeS3Credentials bool `json:"include_s3_credentials"`
}
type Config struct {
	Version        int      `json:"version"`
	SingleUserMode bool     `json:"single_user_mode"`
	ConsoleColors  bool     `json:"console_colors"`
	Listen         string   `json:"listen"`
	Database       Database `json:"database"`
	Images         Location `json:"images"`
	Backup         Backup   `json:"backup"`
	S3             []S3     `json:"s3"`
	AdminUserID    int64    `json:"admin_user_id"`
}

func Default() Config {
	return Config{Version: 1, SingleUserMode: true, ConsoleColors: true, Listen: "127.0.0.1:8081", Database: Database{Driver: "sqlite", SQLitePath: "data/database.sqlite", Postgres: Postgres{Port: 5432, SSLMode: "require"}}, Images: Location{Type: "local", Path: "data/files"}, Backup: Backup{Location: Location{Type: "local", Path: "data/backups"}, IncludeConfig: true, IncludeImages: true, IncludeDBCredentials: false, IncludeS3Credentials: false}, S3: []S3{}}
}
func (c Config) ForBackup(includeDBCredentials, includeS3Credentials bool) Config {
	if !includeDBCredentials {
		c.Database.Postgres = Postgres{Port: 5432, SSLMode: "require"}
	}
	c.S3 = append([]S3{}, c.S3...)
	if !includeS3Credentials {
		for i := range c.S3 {
			c.S3[i].AccessKey = ""
			c.S3[i].SecretKey = ""
		}
	}
	return c
}
func (c Config) Redacted() Config {
	c.Database.Postgres.Password = ""
	c.S3 = append([]S3{}, c.S3...)
	for i := range c.S3 {
		c.S3[i].SecretKey = ""
		c.S3[i].AccessKey = ""
	}
	return c
}

// LoopbackOnly reports whether the configured listener is local-only.
func (c Config) LoopbackOnly() bool {
	host, _, err := net.SplitHostPort(c.Listen)
	return err != nil || strings.EqualFold(host, "localhost") || net.ParseIP(host).IsLoopback()
}

func (c Config) Validate() error {
	if c.Version != 1 {
		return errors.New("unsupported config version")
	}
	host, port, err := net.SplitHostPort(c.Listen)
	if err != nil {
		return errors.New("invalid listen address")
	}
	if n, e := strconv.Atoi(port); e != nil || n < 1 || n > 65535 {
		return errors.New("invalid listen port")
	}
	ip := net.ParseIP(host)
	if ip == nil && !strings.EqualFold(host, "localhost") {
		return errors.New("listen address must be an IPv4 or IPv6 address")
	}
	if c.AdminUserID < 0 {
		return errors.New("invalid administrator")
	}
	if c.Database.Driver == "sqlite" {
		if strings.TrimSpace(c.Database.SQLitePath) == "" {
			return errors.New("SQLite path required")
		}
	} else if c.Database.Driver == "postgres" {
		p := c.Database.Postgres
		if p.Host == "" || p.Port < 1 || p.Port > 65535 || p.Database == "" || p.User == "" {
			return errors.New("PostgreSQL connection fields required")
		}
		switch p.SSLMode {
		case "disable", "allow", "prefer", "require", "verify-ca", "verify-full":
		default:
			return errors.New("invalid PostgreSQL SSL mode")
		}
	} else {
		return errors.New("invalid database driver")
	}
	ids := map[string]bool{}
	for _, s := range c.S3 {
		if s.ID == "" || ids[s.ID] || s.Name == "" || s.Region == "" || s.Bucket == "" || s.AccessKey == "" || s.SecretKey == "" {
			return errors.New("invalid or duplicate S3 configuration")
		}
		u, e := url.Parse(s.Endpoint)
		if e != nil || u.Host == "" || u.User != nil || u.RawQuery != "" || u.Fragment != "" || (u.Scheme != "https" && u.Scheme != "http") {
			return errors.New("invalid S3 endpoint")
		}
		ids[s.ID] = true
	}
	for _, loc := range []Location{c.Images, c.Backup.Location} {
		switch loc.Type {
		case "local":
			if strings.TrimSpace(loc.Path) == "" {
				return errors.New("local path required")
			}
		case "s3":
			if !ids[loc.S3ID] {
				return errors.New("unknown S3 storage")
			}
		default:
			return errors.New("invalid storage type")
		}
	}
	return nil
}
func Resolve(base, p string) string {
	if filepath.IsAbs(p) {
		return filepath.Clean(p)
	}
	return filepath.Join(base, p)
}
func (c Config) DSN(base string) (string, error) {
	if c.Database.Driver == "sqlite" {
		p, err := filepath.Abs(Resolve(base, c.Database.SQLitePath))
		if err != nil {
			return "", err
		}
		if err = os.MkdirAll(filepath.Dir(p), 0700); err != nil {
			return "", err
		}
		p = filepath.ToSlash(p)
		if !strings.HasPrefix(p, "/") {
			p = "/" + p
		}
		u := url.URL{Scheme: "file", Path: p}
		q := url.Values{}
		q.Add("_pragma", "foreign_keys(1)")
		q.Add("_pragma", "busy_timeout(5000)")
		u.RawQuery = q.Encode()
		return u.String(), nil
	}
	if c.Database.Driver != "postgres" {
		return "", errors.New("invalid database driver")
	}
	p := c.Database.Postgres
	u := url.URL{Scheme: "postgres", Host: net.JoinHostPort(p.Host, strconv.Itoa(p.Port)), Path: "/" + p.Database, User: url.UserPassword(p.User, p.Password)}
	q := url.Values{"sslmode": {p.SSLMode}}
	u.RawQuery = q.Encode()
	return u.String(), nil
}

type File struct {
	mu     sync.Mutex
	path   string
	config Config
}

func Open(path string) (*File, error) {
	path, e := filepath.Abs(path)
	if e != nil {
		return nil, e
	}
	f := &File{path: path, config: Default()}
	in, e := os.Open(path)
	if errors.Is(e, os.ErrNotExist) {
		if e = f.save(f.config); e != nil {
			return nil, e
		}
		return f, nil
	}
	if e != nil {
		return nil, e
	}
	defer in.Close()
	dec := json.NewDecoder(io.LimitReader(in, 1<<20))
	dec.DisallowUnknownFields()
	if e = dec.Decode(&f.config); e != nil {
		return nil, fmt.Errorf("invalid config JSON: %T", e)
	}
	var extra any
	if e = dec.Decode(&extra); e != io.EOF {
		return nil, errors.New("unexpected trailing config data")
	}
	if e = f.config.Validate(); e != nil {
		return nil, e
	}
	return f, nil
}
func (f *File) Base() string { return filepath.Dir(f.path) }
func (f *File) Get() Config {
	f.mu.Lock()
	defer f.mu.Unlock()
	c := f.config
	c.S3 = append([]S3{}, c.S3...)
	return c
}
func (f *File) Save(c Config) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if e := c.Validate(); e != nil {
		return e
	}
	if e := f.save(c); e != nil {
		return e
	}
	f.config = c
	return nil
}
func (f *File) save(c Config) error {
	if e := os.MkdirAll(filepath.Dir(f.path), 0700); e != nil {
		return e
	}
	tmp, e := os.CreateTemp(filepath.Dir(f.path), ".config-*.tmp")
	if e != nil {
		return e
	}
	defer os.Remove(tmp.Name())
	e = tmp.Chmod(0600)
	if e == nil {
		enc := json.NewEncoder(tmp)
		enc.SetIndent("", "  ")
		e = enc.Encode(c)
	}
	if e == nil {
		e = tmp.Sync()
	}
	ce := tmp.Close()
	if e != nil {
		return e
	}
	if ce != nil {
		return ce
	}
	return os.Rename(tmp.Name(), f.path)
}

// MergeSecrets fills redacted values only for an unchanged destination.
// A changed host/bucket must never silently receive another host's secret.
func (c *Config) MergeSecrets(old Config) {
	p, o := &c.Database.Postgres, old.Database.Postgres
	if p.Password == "" && p.Host == o.Host && p.Port == o.Port && p.Database == o.Database && p.User == o.User && p.SSLMode == o.SSLMode {
		p.Password = o.Password
	}
	for i := range c.S3 {
		n := &c.S3[i]
		for _, s := range old.S3 {
			if n.ID == s.ID && n.Endpoint == s.Endpoint && n.Bucket == s.Bucket && n.Region == s.Region && n.PathStyle == s.PathStyle {
				if n.AccessKey == "" {
					n.AccessKey = s.AccessKey
				}
				if n.SecretKey == "" && n.AccessKey == s.AccessKey {
					n.SecretKey = s.SecretKey
				}
				break
			}
		}
	}
}
