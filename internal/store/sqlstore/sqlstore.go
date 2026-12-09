package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net"
	"strings"
	"unicode/utf8"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	_ "github.com/jackc/pgx/v5/stdlib"
	_ "modernc.org/sqlite"
)

type DB struct {
	SQL     *sql.DB
	dialect store.Dialect
	blobs   media.Blobs
}

var _ store.Repository = (*DB)(nil)

func Open(ctx context.Context, dialect store.Dialect, dsn string) (*DB, error) {
	if strings.TrimSpace(dsn) == "" {
		return nil, errors.New("database DSN is required")
	}
	driver := string(dialect)
	switch dialect {
	case store.Postgres:
		driver = "pgx"
	case store.SQLite:
	default:
		return nil, fmt.Errorf("unsupported database dialect %q", dialect)
	}
	db, err := sql.Open(driver, dsn)
	if err != nil {
		return nil, err
	}
	if dialect == store.SQLite {
		// Serialize SQLite access while we port transactional write paths.
		// DSN options apply to every physical connection.
		db.SetMaxOpenConns(1)
		db.SetMaxIdleConns(1)
		if _, err = db.ExecContext(ctx, "PRAGMA foreign_keys=ON"); err != nil {
			db.Close()
			return nil, err
		}
		if _, err = db.ExecContext(ctx, "PRAGMA busy_timeout=5000"); err != nil {
			db.Close()
			return nil, err
		}
	} else {
		db.SetMaxOpenConns(10)
		db.SetMaxIdleConns(5)
	}
	if err = db.PingContext(ctx); err != nil {
		db.Close()
		return nil, err
	}
	return &DB{SQL: db, dialect: dialect}, nil
}

func (d *DB) Close() error { return d.SQL.Close() }

func (d *DB) Dialect() store.Dialect { return d.dialect }

// Placeholder is used by repositories when constructing parameterized SQL.
func (d *DB) Placeholder(n int) string {
	if d.dialect == store.Postgres {
		return fmt.Sprintf("$%d", n)
	}
	return "?"
}

func (d *DB) Authenticate(ctx context.Context, token, ip, agent string) (int64, error) {
	token = strings.ToLower(strings.TrimSpace(token))
	if token == "" {
		return 0, store.ErrUnauthorized
	}
	// Update the same token usage metadata as Laravel, only if still valid.
	// UPDATE RETURNING avoids a read/revocation race. A deleted owner is denied.
	p := d.Placeholder
	if net.ParseIP(ip) == nil {
		ip = ""
	}
	var ipValue any
	if ip != "" {
		ipValue = ip
	}
	for utf8.RuneCountInString(agent) > 512 {
		_, size := utf8.DecodeLastRuneInString(agent)
		agent = agent[:len(agent)-size]
	}
	ipParam := p(1)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	q := "UPDATE user_token SET last_used_at=CURRENT_TIMESTAMP, last_used_ip=COALESCE(" + ipParam + ",last_used_ip), user_agent=" + p(2) + ", updated_at=CURRENT_TIMESTAMP WHERE token=" + p(3) + " AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > CURRENT_TIMESTAMP) AND EXISTS (SELECT 1 FROM \"user\" u WHERE u.id=user_token.user_id AND u.deleted_at IS NULL) RETURNING user_id"
	var owner int64
	err := d.SQL.QueryRowContext(ctx, q, ipValue, agent, token).Scan(&owner)
	if errors.Is(err, sql.ErrNoRows) {
		return 0, store.ErrUnauthorized
	}
	return owner, err
}

func (d *DB) Units(ctx context.Context, owner int64) ([]store.Unit, error) {
	p := d.Placeholder
	q := "SELECT u.id,u.user_id,u.title_short,u.title_full,(SELECT count(*) FROM property p WHERE p.unit_id=u.id AND p.user_id=u.user_id AND p.deleted_at IS NULL),u.created_at,u.updated_at FROM unit u WHERE u.user_id=" + p(1) + " AND u.deleted_at IS NULL ORDER BY u.id"
	rows, err := d.SQL.QueryContext(ctx, q, owner)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	result := make([]store.Unit, 0)
	for rows.Next() {
		var u store.Unit
		var created, updated sql.NullTime
		if err := rows.Scan(&u.ID, &u.UserID, &u.TitleShort, &u.TitleFull, &u.PropertiesCount, &created, &updated); err != nil {
			return nil, err
		}
		if created.Valid {
			s := store.LaravelTime(created.Time)
			u.CreatedAt = &s
		}
		if updated.Valid {
			s := store.LaravelTime(updated.Time)
			u.UpdatedAt = &s
		}
		result = append(result, u)
	}
	return result, rows.Err()
}
