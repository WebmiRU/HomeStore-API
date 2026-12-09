package sqlstore

import (
	"context"
	"errors"
	"os"
	"testing"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func TestSQLiteRepository(t *testing.T) {
	testRepository(t, store.SQLite, "file::memory:?_pragma=foreign_keys(1)&_pragma=busy_timeout(5000)")
}
func TestPostgresRepository(t *testing.T) {
	dsn := os.Getenv("HOMESTORE_TEST_POSTGRES_DSN")
	if dsn == "" {
		t.Skip("set isolated PostgreSQL test DSN")
	}
	testRepository(t, store.Postgres, dsn)
}
func testRepository(t *testing.T, dialect store.Dialect, dsn string) {
	t.Helper()
	ctx := context.Background()
	db, err := Open(ctx, dialect, dsn)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	// TEMP tables on one physical connection never modify existing schema.
	db.SQL.SetMaxOpenConns(1)
	db.SQL.SetMaxIdleConns(1)
	ipType := "TEXT"
	if dialect == store.Postgres {
		ipType = "INET"
	}
	stmts := []string{
		"CREATE TEMP TABLE \"user\" (id BIGINT PRIMARY KEY, deleted_at TIMESTAMP)",
		"CREATE TEMP TABLE user_token (id BIGINT PRIMARY KEY,user_id BIGINT,token TEXT,revoked_at TIMESTAMP,expires_at TIMESTAMP,last_used_at TIMESTAMP,last_used_ip " + ipType + ",user_agent TEXT,updated_at TIMESTAMP)",
		"CREATE TEMP TABLE unit (id BIGINT PRIMARY KEY,user_id BIGINT,title_short TEXT,title_full TEXT,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP)",
		"CREATE TEMP TABLE property (id BIGINT PRIMARY KEY,user_id BIGINT,unit_id BIGINT,deleted_at TIMESTAMP)",
		"INSERT INTO \"user\" (id) VALUES (1),(2)",
		"INSERT INTO user_token (id,user_id,token) VALUES (1,1,'valid'),(2,2,'other')",
		"INSERT INTO user_token (id,user_id,token,revoked_at) VALUES (3,1,'revoked',CURRENT_TIMESTAMP)",
		"INSERT INTO user_token (id,user_id,token,expires_at) VALUES (4,1,'expired','2000-01-01 00:00:00')",
		"INSERT INTO unit (id,user_id,title_short,title_full,created_at) VALUES (1,1,'кг','килограмм','2026-01-01 12:00:00'),(2,2,'м','метр',NULL)",
		"INSERT INTO unit (id,user_id,title_short,title_full,deleted_at) VALUES (3,1,'шт','штука',CURRENT_TIMESTAMP)",
		"INSERT INTO property (id,user_id,unit_id) VALUES (1,1,1),(2,2,1)",
		"INSERT INTO property (id,user_id,unit_id,deleted_at) VALUES (3,1,1,CURRENT_TIMESTAMP)",
	}
	for _, s := range stmts {
		if _, err := db.SQL.ExecContext(ctx, s); err != nil {
			t.Fatal(err)
		}
	}
	for _, tok := range []string{"invalid", "revoked", "expired"} {
		if _, err := db.Authenticate(ctx, tok, "127.0.0.1", "test"); !errors.Is(err, store.ErrUnauthorized) {
			t.Fatalf("%s: %v", tok, err)
		}
	}
	owner, err := db.Authenticate(ctx, "VALID", "127.0.0.1", "test")
	if err != nil || owner != 1 {
		t.Fatalf("owner=%d err=%v", owner, err)
	}
	var used string
	if err := db.SQL.QueryRowContext(ctx, "SELECT user_agent FROM user_token WHERE id=1").Scan(&used); err != nil || used != "test" {
		t.Fatal(used, err)
	}
	units, err := db.Units(ctx, 1)
	if err != nil {
		t.Fatal(err)
	}
	if len(units) != 1 || units[0].ID != 1 || units[0].PropertiesCount != 1 || units[0].CreatedAt == nil || *units[0].CreatedAt != "2026-01-01T12:00:00.000000Z" {
		t.Fatalf("%+v", units)
	}
	units, err = db.Units(ctx, 2)
	if err != nil || len(units) != 1 || units[0].ID != 2 {
		t.Fatal(units, err)
	}
	units, err = db.Units(ctx, 999)
	if err != nil || units == nil || len(units) != 0 {
		t.Fatal(units, err)
	}
}
