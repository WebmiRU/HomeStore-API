package sqlstore

import (
	"context"
	"encoding/json"
	"errors"
	"regexp"
	"testing"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func TestSQLiteAuthAndMigration(t *testing.T) {
	ctx := context.Background()
	db, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)&_pragma=busy_timeout(5000)")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	for range 2 {
		if err = db.MigrateSQLite(ctx); err != nil {
			t.Fatal(err)
		}
	}
	if _, err = db.SQL.ExecContext(ctx, "INSERT INTO \"user\" (id,name,email,password) VALUES (1,'Fixture A','a@example.test',?)", "$2y$04$R7tl8Bm0T7a9qz18QX3OWOXFrM1bR37SAF2pAmL4ZZSksFrk.Tfk2"); err != nil {
		t.Fatal(err)
	}
	if _, err = db.SQL.ExecContext(ctx, "INSERT INTO user_token (user_id,token) VALUES (999,'invalid-owner')"); err == nil {
		t.Fatal("foreign keys disabled")
	}
	if _, err = db.Login(ctx, "a@example.test", "incorrect", "127.0.0.1", "fixture"); !errors.Is(err, store.ErrCredentials) {
		t.Fatal(err)
	}
	result, err := db.Login(ctx, "a@example.test", "fixture-password", "127.0.0.1", "fixture")
	if err != nil {
		t.Fatal(err)
	}
	if !regexp.MustCompile("^[0-9a-f]{128}$").MatchString(result.Token) || result.User.ID != 1 || result.User.Email != "a@example.test" {
		t.Fatal("invalid login result")
	}
	owner, err := db.Authenticate(ctx, result.Token, "127.0.0.1", "fixture")
	if err != nil || owner != 1 {
		t.Fatal(owner, err)
	}
	if err = db.Logout(ctx, owner, result.Token, "127.0.0.1", "fixture"); err != nil {
		t.Fatal(err)
	}
	if _, err = db.Authenticate(ctx, result.Token, "127.0.0.1", "fixture"); !errors.Is(err, store.ErrUnauthorized) {
		t.Fatal("revoked token accepted", err)
	}
	rows, err := db.SQL.QueryContext(ctx, "SELECT action,payload,actor_id,owner_id,target_user_id FROM audit_log ORDER BY id")
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()
	var actions []string
	for rows.Next() {
		var action, payload string
		var actor, owner, target int
		if err = rows.Scan(&action, &payload, &actor, &owner, &target); err != nil {
			t.Fatal(err)
		}
		var p map[string]any
		if err = json.Unmarshal([]byte(payload), &p); err != nil {
			t.Fatal(err)
		}
		if actor != 1 || owner != 1 || target != 1 || p["entity_type"] != "user" || p["entity_id"] != float64(1) {
			t.Fatal("audit ownership/payload mismatch", p)
		}
		if action == "auth.login" && p["method"] != "password" {
			t.Fatal("missing auth method")
		}
		actions = append(actions, action)
	}
	if err = rows.Err(); err != nil {
		t.Fatal(err)
	}
	rows.Close()
	if len(actions) != 2 || actions[0] != "auth.login" || actions[1] != "auth.logout" {
		t.Fatal(actions)
	}
	// Simulate failure after a token write: both login and logout must roll back.
	second, err := db.Login(ctx, "a@example.test", "fixture-password", "127.0.0.1", "fixture")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = db.SQL.ExecContext(ctx, "CREATE TRIGGER reject_audit BEFORE INSERT ON audit_log BEGIN SELECT RAISE(ABORT,'fixture failure'); END"); err != nil {
		t.Fatal(err)
	}
	if _, err = db.Login(ctx, "a@example.test", "fixture-password", "127.0.0.1", "fixture"); err == nil {
		t.Fatal("login ignored audit failure")
	}
	var count int
	if err = db.SQL.QueryRowContext(ctx, "SELECT count(*) FROM user_token").Scan(&count); err != nil || count != 2 {
		t.Fatal(count, err)
	}
	if err = db.Logout(ctx, 1, second.Token, "127.0.0.1", "fixture"); err == nil {
		t.Fatal("logout ignored audit failure")
	}
	if _, err = db.Authenticate(ctx, second.Token, "127.0.0.1", "fixture"); err != nil {
		t.Fatal("failed logout revoked token", err)
	}
}
