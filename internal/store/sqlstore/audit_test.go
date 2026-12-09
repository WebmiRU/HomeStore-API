package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestAuditReportsSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')"); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO audit_log(owner_id,actor_id,action,payload,created_at) VALUES(1,1,'operation.writeoff','{\"entity_type\":\"item\",\"entity_id\":99,\"property_id\":7,\"property_title\":\"Mass\",\"amount\":2.5}','2026-01-01 23:00:00'),(2,2,'operation.writeoff','{\"entity_type\":\"item\",\"entity_id\":99,\"property_id\":7,\"amount\":50}','2026-01-01 23:00:00')"); err != nil {
		t.Fatal(err)
	}
	id := int64(99)
	f := store.AuditFilter{Entity: "item", EntityID: &id}
	rows, total, err := d.AuditEntries(ctx, 1, f, 25, 0)
	if err != nil || total != 1 || len(rows) != 1 {
		t.Fatal(rows, total, err)
	}
	stats, err := d.AuditStats(ctx, 1, f, []string{"day", "action"}, "day", 120)
	if err != nil || len(stats) != 1 || stats[0]["bucket"] != "2026-01-02" {
		t.Fatal(stats, err)
	}
	summary, err := d.AuditPartialSummary(ctx, 1, f)
	if err != nil || len(summary) != 1 || summary[0]["writeoff"] != 2.5 {
		t.Fatal(summary, err)
	}
	out, err := d.AuditBalance(ctx, 1, f)
	if err != nil || len(out["data"].([]map[string]any)) != 0 {
		t.Fatal(out, err)
	}
}
