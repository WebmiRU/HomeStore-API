package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestUnitLifecycleSQLite(t *testing.T) {
	ctx := context.Background()
	db, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	if err = db.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = db.SQL.ExecContext(ctx, "INSERT INTO \"user\"(id,name,email) VALUES (1,'A','a@example.test'),(2,'B','b@example.test')"); err != nil {
		t.Fatal(err)
	}
	short, full := "кг", "килограмм"
	p := store.UnitPatch{Short: &short, Full: &full}
	u, err := db.SaveUnit(ctx, 1, 0, p, "127.0.0.1", "test")
	if err != nil || u.User.ID != 1 {
		t.Fatal(u, err)
	}
	if _, err = db.SaveUnit(ctx, 1, 0, p, "", ""); !errors.Is(err, store.ErrDuplicateUnit) {
		t.Fatal("duplicate", err)
	}
	if _, err = db.SaveUnit(ctx, 2, 0, p, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = db.UnitDetail(ctx, 2, u.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("cross owner", err)
	}
	if err = db.DeleteUnit(ctx, 2, u.ID, "", ""); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("cross owner deletion", err)
	}
	if _, err = db.SQL.ExecContext(ctx, "INSERT INTO property(user_id,unit_id) VALUES(1,?)", u.ID); err != nil {
		t.Fatal(err)
	}
	full = "Килограмм"
	updated, err := db.SaveUnit(ctx, 1, u.ID, store.UnitPatch{Full: &full}, "", "")
	if err != nil || updated.TitleFull != full || updated.PropertiesCount != 1 {
		t.Fatal(updated, err)
	}
	list, total, err := db.UnitDetails(ctx, 1, 15, 0)
	if err != nil || len(list) != 1 || total != 1 {
		t.Fatal(list, total, err)
	}
	if err = db.DeleteUnit(ctx, 1, u.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = db.UnitDetail(ctx, 1, u.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	var linked int64
	if err = db.SQL.QueryRowContext(ctx, "SELECT unit_id FROM property WHERE user_id=1").Scan(&linked); err != nil || linked != u.ID {
		t.Fatal("soft deletion broke property", linked, err)
	}
	if _, err = db.SaveUnit(ctx, 1, 0, p, "", ""); err != nil {
		t.Fatal("reuse deleted name", err)
	}
	var auditCount int
	if err = db.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log WHERE owner_id=1").Scan(&auditCount); err != nil || auditCount != 4 {
		t.Fatal(auditCount, err)
	}
}
