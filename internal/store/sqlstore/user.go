package sqlstore

import (
	"context"
	"database/sql"
	"encoding/json"
	"errors"
	"net"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/jackc/pgx/v5/pgconn"
	"golang.org/x/crypto/bcrypt"
	"modernc.org/sqlite"
)

var _ store.UserRepository = (*DB)(nil)

const userSelect = "SELECT u.id,u.name,u.email,u.created_at,u.updated_at,i.path,i.sha256,i.mime,i.width,i.height,u.avatar_id FROM \"user\" u LEFT JOIN image i ON i.id=u.avatar_id WHERE u.deleted_at IS NULL"

func scanUser(s scanner) (store.User, *int64, error) {
	var u store.User
	var path, sha, mime sql.NullString
	var width, height, avatar sql.NullInt64
	var created, updated sql.NullTime
	err := s.Scan(&u.ID, &u.Name, &u.Email, &created, &updated, &path, &sha, &mime, &width, &height, &avatar)
	if errors.Is(err, sql.ErrNoRows) {
		return u, nil, store.ErrNotFound
	}
	if err != nil {
		return u, nil, err
	}
	u.CreatedAt = timePtr(created)
	u.UpdatedAt = timePtr(updated)
	if path.Valid {
		v := imageURL(path.String)
		u.AvatarURL = &v
	}
	if sha.Valid {
		u.AvatarSHA = &sha.String
	}
	u.AvatarWidth = intPtr(width)
	u.AvatarHeight = intPtr(height)
	if width.Valid && height.Valid && mime.String != "image/svg+xml" {
		u.AvatarThumbs = map[string]int64{"cover": min(width.Int64, height.Int64), "contain": max(width.Int64, height.Int64)}
	}
	return u, intPtr(avatar), nil
}
func (d *DB) user(ctx context.Context, q queryer, id int64, lock bool) (store.User, *int64, error) {
	stmt := userSelect + " AND u.id=" + d.Placeholder(1)
	if lock && d.dialect == store.Postgres {
		stmt += " FOR UPDATE OF u"
	}
	return scanUser(q.QueryRowContext(ctx, stmt, id))
}
func (d *DB) User(ctx context.Context, id int64) (store.User, error) {
	u, _, err := d.user(ctx, d.SQL, id, false)
	return u, err
}
func (d *DB) Users(ctx context.Context, limit, offset int64) ([]store.User, int64, error) {
	var total int64
	if err := d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM \"user\" WHERE deleted_at IS NULL").Scan(&total); err != nil {
		return nil, 0, err
	}
	q := userSelect + " ORDER BY u.id DESC"
	args := []any{}
	if limit > 0 {
		q += " LIMIT " + d.Placeholder(1) + " OFFSET " + d.Placeholder(2)
		args = append(args, limit, offset)
	}
	rows, err := d.SQL.QueryContext(ctx, q, args...)
	if err != nil {
		return nil, 0, err
	}
	defer rows.Close()
	result := []store.User{}
	for rows.Next() {
		u, _, err := scanUser(rows)
		if err != nil {
			return nil, 0, err
		}
		result = append(result, u)
	}
	return result, total, rows.Err()
}
func duplicateEmail(err error) error {
	var pg *pgconn.PgError
	if errors.As(err, &pg) && pg.Code == "23505" && (pg.ConstraintName == "user_email_unique" || pg.ConstraintName == "user_email_key") {
		return store.ErrDuplicateEmail
	}
	var sq *sqlite.Error
	if errors.As(err, &sq) && sq.Code() == 2067 && strings.Contains(err.Error(), "user.email") {
		return store.ErrDuplicateEmail
	}
	return err
}
func passwordHash(password *string) (string, error) {
	if password == nil || *password == "" {
		return "", nil
	}
	if len(*password) > 72 {
		return "", store.ErrPasswordLength
	}
	hash, err := bcrypt.GenerateFromPassword([]byte(*password), 12)
	if err != nil {
		return "", err
	}
	// Laravel validates the bcrypt algorithm by prefix.
	return strings.Replace(string(hash), "$2a$", "$2y$", 1), nil
}
func userSnapshot(u store.User, avatar *int64, deleted bool) map[string]any {
	m := map[string]any{"id": u.ID, "name": u.Name, "email": u.Email, "created_at": dbTimestamp(u.CreatedAt), "updated_at": dbTimestamp(u.UpdatedAt)}
	if deleted {
		m["avatar_id"] = avatar
		m["deleted_at"] = nil
	}
	return m
}
func (d *DB) userAudit(ctx context.Context, tx *sql.Tx, action string, actor, target int64, ip, agent string, payload map[string]any) error {
	payload["entity_type"] = "user"
	payload["entity_id"] = target
	data, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	var address, actorValue any
	if net.ParseIP(ip) != nil {
		address = ip
	}
	if actor > 0 {
		actorValue = actor
	}
	r := []rune(agent)
	if len(r) > 512 {
		agent = string(r[:512])
	}
	p := d.Placeholder
	ipParam := p(6)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	q := "INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, q, actorValue, target, target, "user."+action, string(data), address, agent)
	return err
}
func (d *DB) createUser(ctx context.Context, tx *sql.Tx, actor int64, patch store.UserPatch, hash, ip, agent string) (store.User, error) {
	if patch.Name == nil || patch.Email == nil || hash == "" {
		return store.User{}, errors.New("missing initial user fields")
	}
	var id int64
	p := d.Placeholder
	now := nowSQL()
	q := "INSERT INTO \"user\"(name,email,password,created_at,updated_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + ") RETURNING id"
	if err := tx.QueryRowContext(ctx, q, *patch.Name, *patch.Email, hash, now, now).Scan(&id); err != nil {
		return store.User{}, duplicateEmail(err)
	}
	u, avatar, err := d.user(ctx, tx, id, false)
	if err != nil {
		return u, err
	}
	if err = d.userAudit(ctx, tx, "created", actor, id, ip, agent, map[string]any{"snapshot": userSnapshot(u, avatar, false)}); err != nil {
		return u, err
	}
	return u, nil
}
func (d *DB) SaveUser(ctx context.Context, actor, id int64, patch store.UserPatch, ip, agent string) (store.User, error) {
	if actor <= 0 || id != 0 && actor != id {
		return store.User{}, store.ErrForbidden
	}
	hash, err := passwordHash(patch.Password)
	if err != nil {
		return store.User{}, err
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.User{}, err
	}
	defer tx.Rollback()
	if id == 0 {
		u, err := d.createUser(ctx, tx, actor, patch, hash, ip, agent)
		if err != nil {
			return u, err
		}
		return u, tx.Commit()
	}
	before, _, err := d.user(ctx, tx, id, true)
	if err != nil {
		return before, err
	}
	name, email := before.Name, before.Email
	changes := map[string]any{}
	if patch.Name != nil && *patch.Name != name {
		changes["name"] = []any{name, *patch.Name}
		name = *patch.Name
	}
	if patch.Email != nil && *patch.Email != email {
		changes["email"] = []any{email, *patch.Email}
		email = *patch.Email
	}
	if len(changes) == 0 && hash == "" {
		return before, tx.Commit()
	}
	p := d.Placeholder
	now := nowSQL()
	if hash != "" {
		if _, err = tx.ExecContext(ctx, "UPDATE \"user\" SET name="+p(1)+",email="+p(2)+",password="+p(3)+",updated_at="+p(4)+" WHERE id="+p(5), name, email, hash, now, id); err != nil {
			return before, duplicateEmail(err)
		}
		// Record a change without storing hashes or plaintext.
		changes["password_changed"] = true
	} else {
		if _, err = tx.ExecContext(ctx, "UPDATE \"user\" SET name="+p(1)+",email="+p(2)+",updated_at="+p(3)+" WHERE id="+p(4), name, email, now, id); err != nil {
			return before, duplicateEmail(err)
		}
	}
	after, _, err := d.user(ctx, tx, id, false)
	if err != nil {
		return after, err
	}
	if dbTimestamp(before.UpdatedAt) != dbTimestamp(after.UpdatedAt) {
		changes["updated_at"] = []any{dbTimestamp(before.UpdatedAt), dbTimestamp(after.UpdatedAt)}
	}
	if err = d.userAudit(ctx, tx, "updated", actor, id, ip, agent, map[string]any{"changes": changes}); err != nil {
		return after, err
	}
	return after, tx.Commit()
}
func (d *DB) DeleteUser(ctx context.Context, actor, id int64, ip, agent string) error {
	if actor <= 0 || actor != id {
		return store.ErrForbidden
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	u, avatar, err := d.user(ctx, tx, id, true)
	if err != nil {
		return err
	}
	p := d.Placeholder
	now := nowSQL()
	if _, err = tx.ExecContext(ctx, "UPDATE \"user\" SET deleted_at="+p(1)+",updated_at="+p(2)+" WHERE id="+p(3), now, now, id); err != nil {
		return err
	}
	if err = d.userAudit(ctx, tx, "deleted", actor, id, ip, agent, map[string]any{"snapshot": userSnapshot(u, avatar, true)}); err != nil {
		return err
	}
	return tx.Commit()
}

// BootstrapUser is an explicit local-console operation, only on an empty
// SQLite database. It cannot reset or replace an existing user's password.
func (d *DB) BootstrapUser(ctx context.Context, patch store.UserPatch) (store.User, error) {
	if d.dialect != store.SQLite && d.dialect != store.Postgres {
		return store.User{}, errors.New("unsupported bootstrap database")
	}
	hash, err := passwordHash(patch.Password)
	if err != nil {
		return store.User{}, err
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.User{}, err
	}
	defer tx.Rollback()
	if d.dialect == store.Postgres {
		if _, err = tx.ExecContext(ctx, "LOCK TABLE public.\"user\" IN SHARE ROW EXCLUSIVE MODE"); err != nil {
			return store.User{}, err
		}
	}
	var n int64
	if err = tx.QueryRowContext(ctx, "SELECT count(*) FROM \"user\"").Scan(&n); err != nil {
		return store.User{}, err
	}
	if n != 0 {
		return store.User{}, store.ErrBootstrapExists
	}
	u, err := d.createUser(ctx, tx, 0, patch, hash, "", "local bootstrap")
	if err != nil {
		return u, err
	}
	return u, tx.Commit()
}
