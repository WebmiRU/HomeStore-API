package sqlstore

import (
	"context"
	"crypto/rand"
	"crypto/sha512"
	"database/sql"
	"encoding/hex"
	"encoding/json"
	"errors"
	"net"
	"strings"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"golang.org/x/crypto/bcrypt"
)

func (d *DB) Login(ctx context.Context, email, password, ip, agent string) (store.LoginResult, error) {
	var out store.LoginResult
	var hash sql.NullString
	var path, sha, mime sql.NullString
	var width, height sql.NullInt64
	var created, updated sql.NullTime
	q := "SELECT u.id,u.name,u.email,u.password,u.created_at,u.updated_at,i.path,i.sha256,i.mime,i.width,i.height FROM \"user\" u LEFT JOIN image i ON i.id=u.avatar_id WHERE u.email=" + d.Placeholder(1) + " AND u.deleted_at IS NULL"
	err := d.SQL.QueryRowContext(ctx, q, email).Scan(&out.User.ID, &out.User.Name, &out.User.Email, &hash, &created, &updated, &path, &sha, &mime, &width, &height)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return out, err
	}
	// Always perform a bcrypt check even when the account does not exist.
	encoded := "$2y$12$92IXUNpkjO0rOQ5byMi.Ye4oKoEa3Ro9llC/.og/at2uheWG/igi."
	if hash.Valid {
		encoded = hash.String
	}
	// Laravel's bcrypt hashes use the $2y$ prefix; x/crypto accepts it.
	if bcrypt.CompareHashAndPassword([]byte(encoded), []byte(password)) != nil || err != nil || !hash.Valid {
		return store.LoginResult{}, store.ErrCredentials
	}
	if created.Valid {
		s := store.LaravelTime(created.Time)
		out.User.CreatedAt = &s
	}
	if updated.Valid {
		s := store.LaravelTime(updated.Time)
		out.User.UpdatedAt = &s
	}
	if path.Valid {
		url := imageURL(path.String)
		out.User.AvatarURL = &url
	}
	if sha.Valid {
		out.User.AvatarSHA = &sha.String
	}
	if width.Valid {
		out.User.AvatarWidth = &width.Int64
	}
	if height.Valid {
		out.User.AvatarHeight = &height.Int64
	}
	if width.Valid && height.Valid && mime.String != "image/svg+xml" {
		out.User.AvatarThumbs = map[string]int64{"cover": min(width.Int64, height.Int64), "contain": max(width.Int64, height.Int64)}
	}
	entropy := make([]byte, 1024)
	if _, err := rand.Read(entropy); err != nil {
		return store.LoginResult{}, err
	}
	sum := sha512.Sum512(entropy)
	out.Token = hex.EncodeToString(sum[:])
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return store.LoginResult{}, err
	}
	defer tx.Rollback()
	p := d.Placeholder
	// Recheck the account and password hash after bcrypt (concurrent deletion/password change).
	q = "INSERT INTO user_token (user_id,name,token,created_at,updated_at) SELECT id,'web'," + p(1) + ",CURRENT_TIMESTAMP,CURRENT_TIMESTAMP FROM \"user\" WHERE id=" + p(2) + " AND deleted_at IS NULL AND password=" + p(3)
	res, err := tx.ExecContext(ctx, q, out.Token, out.User.ID, hash.String)
	if err != nil {
		return store.LoginResult{}, err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return store.LoginResult{}, err
	}
	if n != 1 {
		return store.LoginResult{}, store.ErrCredentials
	}
	if err = d.authAudit(ctx, tx, "auth.login", out.User.ID, ip, agent); err != nil {
		return store.LoginResult{}, err
	}
	if err = tx.Commit(); err != nil {
		return store.LoginResult{}, err
	}
	return out, nil
}

func (d *DB) Logout(ctx context.Context, owner int64, token, ip, agent string) error {
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	p := d.Placeholder
	res, err := tx.ExecContext(ctx, "UPDATE user_token SET revoked_at=CURRENT_TIMESTAMP,updated_at=CURRENT_TIMESTAMP WHERE token="+p(1)+" AND user_id="+p(2)+" AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at>CURRENT_TIMESTAMP)", strings.ToLower(strings.TrimSpace(token)), owner)
	if err != nil {
		return err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return err
	}
	if n == 1 {
		if err = d.authAudit(ctx, tx, "auth.logout", owner, ip, agent); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func (d *DB) authAudit(ctx context.Context, tx *sql.Tx, action string, owner int64, ip, agent string) error {
	payload := map[string]any{"entity_type": "user", "entity_id": owner}
	if action == "auth.login" {
		payload["method"] = "password"
	}
	data, err := json.Marshal(payload)
	if err != nil {
		return err
	}
	var address any
	if net.ParseIP(ip) != nil {
		address = ip
	}
	runes := []rune(agent)
	if len(runes) > 512 {
		agent = string(runes[:512])
	}
	p := d.Placeholder
	ipParam := p(6)
	if d.dialect == store.Postgres {
		ipParam = "CAST(" + ipParam + " AS text)::inet"
	}
	q := "INSERT INTO audit_log (actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) VALUES (" + p(1) + "," + p(2) + "," + p(3) + "," + p(4) + "," + p(5) + "," + ipParam + "," + p(7) + ",CURRENT_TIMESTAMP)"
	_, err = tx.ExecContext(ctx, q, owner, owner, owner, action, string(data), address, agent)
	return err
}
