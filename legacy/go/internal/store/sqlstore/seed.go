package sqlstore

import (
	"context"
	"database/sql"
	"errors"
	"golang.org/x/crypto/bcrypt"
)

// SeedLocalUser is idempotent and only creates an account in a new, empty
// database. It never replaces existing owners or credentials.
func (d *DB) SeedLocalUser(ctx context.Context) (int64, error) {
	tx, e := d.SQL.BeginTx(ctx, nil)
	if e != nil {
		return 0, e
	}
	defer tx.Rollback()
	if d.dialect == "postgres" {
		if _, e = tx.ExecContext(ctx, "LOCK TABLE \"user\" IN SHARE ROW EXCLUSIVE MODE"); e != nil {
			return 0, e
		}
	}
	var id int64
	e = tx.QueryRowContext(ctx, "SELECT id FROM \"user\" WHERE deleted_at IS NULL ORDER BY id LIMIT 1").Scan(&id)
	if e == nil {
		return id, tx.Commit()
	}
	if !errors.Is(e, sql.ErrNoRows) {
		return 0, e
	}
	var n int64
	if e = tx.QueryRowContext(ctx, "SELECT count(*) FROM \"user\"").Scan(&n); e != nil {
		return 0, e
	}
	if n != 0 {
		return 0, errors.New("database has only deleted users; restore an active account first")
	}
	p := d.Placeholder
	q := "INSERT INTO \"user\"(name,email,password,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + ",NULL,CURRENT_TIMESTAMP,CURRENT_TIMESTAMP) RETURNING id"
	if e = tx.QueryRowContext(ctx, q, "Пользователь", "local@homestore.invalid").Scan(&id); e != nil {
		return 0, e
	}
	u, avatar, e := d.user(ctx, tx, id, false)
	if e != nil {
		return 0, e
	}
	if e = d.userAudit(ctx, tx, "created", 0, id, "", "local seed", map[string]any{"snapshot": userSnapshot(u, avatar, false)}); e != nil {
		return 0, e
	}
	return id, tx.Commit()
}
func ValidPasswordHash(hash string) bool { _, e := bcrypt.Cost([]byte(hash)); return e == nil }
func (d *DB) UserHasPassword(ctx context.Context, id int64) (bool, error) {
	var hash sql.NullString
	e := d.SQL.QueryRowContext(ctx, "SELECT password FROM \"user\" WHERE id="+d.Placeholder(1)+" AND deleted_at IS NULL", id).Scan(&hash)
	if e != nil {
		return false, e
	}
	return hash.Valid && ValidPasswordHash(hash.String), nil
}
