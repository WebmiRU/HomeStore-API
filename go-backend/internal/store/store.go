// Package store defines persistence contracts independent of the SQL dialect.
package store

import (
	"context"
	"errors"
	"time"
)

var ErrUnauthorized = errors.New("invalid or expired token")

type Dialect string

const (
	SQLite Dialect = "sqlite"
	Postgres Dialect = "postgres"
)

// Capabilities describe the search implementation, not permission or stock rules.
type Capabilities struct {
	Morphology bool
	TrigramSearch bool
}

type Unit struct {
	ID int64 `json:"id"`
	UserID int64 `json:"user_id"`
	TitleShort string `json:"title_short"`
	TitleFull string `json:"title_full"`
	PropertiesCount int64 `json:"properties_count"`
	CreatedAt *string `json:"created_at"`
	UpdatedAt *string `json:"updated_at"`
}

func LaravelTime(t time.Time) string {
	return t.UTC().Format("2006-01-02T15:04:05.000000Z")
}

// Repository is the first vertical slice. Extend with focused interfaces
// for inventory, access, files, audit and search as they are ported.
type Repository interface {
	Authenticate(ctx context.Context, token, ip, agent string) (int64, error)
	Units(ctx context.Context, ownerID int64) ([]Unit, error)
}
