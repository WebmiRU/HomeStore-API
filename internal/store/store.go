// Package store defines persistence contracts independent of the SQL dialect.
package store

import (
	"context"
	"errors"
	"time"
)

var ErrUnauthorized = errors.New("invalid or expired token")
var ErrCredentials = errors.New("invalid credentials")

type Dialect string

const (
	SQLite   Dialect = "sqlite"
	Postgres Dialect = "postgres"
)

// Capabilities describe the search implementation, not permission or stock rules.
type Capabilities struct {
	Morphology    bool
	TrigramSearch bool
}

type Unit struct {
	ID              int64   `json:"id"`
	UserID          int64   `json:"user_id"`
	TitleShort      string  `json:"title_short"`
	TitleFull       string  `json:"title_full"`
	PropertiesCount int64   `json:"properties_count"`
	CreatedAt       *string `json:"created_at"`
	UpdatedAt       *string `json:"updated_at"`
}

func LaravelTime(t time.Time) string {
	return t.UTC().Format("2006-01-02T15:04:05.000000Z")
}

// Repository is the first vertical slice. Extend with focused interfaces
// for inventory, access, files, audit and search as they are ported.
type Repository interface {
	Login(ctx context.Context, email, password, ip, agent string) (LoginResult, error)
	Logout(ctx context.Context, ownerID int64, token, ip, agent string) error
	Authenticate(ctx context.Context, token, ip, agent string) (int64, error)
	Units(ctx context.Context, ownerID int64) ([]Unit, error)
}

type User struct {
	ID           int64            `json:"id"`
	Name         string           `json:"name"`
	Email        string           `json:"email"`
	AvatarURL    *string          `json:"avatar_url"`
	AvatarSHA    *string          `json:"avatar_sha"`
	AvatarWidth  *int64           `json:"avatar_width"`
	AvatarHeight *int64           `json:"avatar_height"`
	AvatarThumbs map[string]int64 `json:"avatar_thumbs"`
	CreatedAt    *string          `json:"created_at"`
	UpdatedAt    *string          `json:"updated_at"`
}
type LoginResult struct {
	Token string `json:"token"`
	User  User   `json:"user"`
}

var ErrNotFound = errors.New("record not found")
var ErrDuplicateUnit = errors.New("unit short title already exists")

type UserBrief struct {
	ID    int64  `json:"id"`
	Name  string `json:"name"`
	Email string `json:"email"`
}
type UnitDetail struct {
	Unit
	User UserBrief `json:"user"`
}
type UnitPatch struct {
	Short *string
	Full  *string
}
type UnitRepository interface {
	UnitDetails(ctx context.Context, owner int64, limit, offset int64) ([]UnitDetail, int64, error)
	UnitDetail(ctx context.Context, owner, id int64) (UnitDetail, error)
	SaveUnit(ctx context.Context, owner, id int64, patch UnitPatch, ip, agent string) (UnitDetail, error)
	DeleteUnit(ctx context.Context, owner, id int64, ip, agent string) error
}
