package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
	"time"
)

func TestOrphanCodeCleanupSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')",
		"INSERT INTO item(id,user_id,title) VALUES(1,1,'item')",
		"INSERT INTO code(code,user_id,created_at) VALUES('old-free',1,'2025-01-01 00:00:00'),('recent-free',1,'2026-12-08 00:00:00'),('foreign',2,'2025-01-01 00:00:00')",
		"INSERT INTO code(code,user_id,created_at,label_list_id) VALUES('blank-label',1,'2025-01-01 00:00:00',999)",
		"INSERT INTO code(code,user_id,created_at,item_id) VALUES('bound',1,'2025-01-01 00:00:00',1)",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	now := time.Date(2026, 12, 9, 0, 0, 0, 0, time.UTC)
	out, err := d.OrphanCodes(ctx, 1, now)
	if err != nil || out.Total != 2 || out.Buckets[0].Count != 1 || out.Buckets[4].Count != 2 || out.Oldest == nil || *out.Oldest != "2025-01-01 00:00:00" {
		t.Fatal(out, err)
	}
	n, err := d.DeleteOrphanCodes(ctx, 1, 30, now)
	if err != nil || n != 1 {
		t.Fatal(n, err)
	}
	n, err = d.DeleteOrphanCodes(ctx, 1, 0, now)
	if err != nil || n != 1 {
		t.Fatal(n, err)
	}
	var count int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM code").Scan(&count); err != nil || count != 3 {
		t.Fatal(count, err)
	}
}
func TestCodeConflictsSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')",
		"INSERT INTO warehouse(id,user_id,title) VALUES(1,2,'shared')",
		"INSERT INTO access_grant(owner_id,user_id,entity_id,rights) VALUES(2,1,1,'[\"view\"]')",
		"INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(1,2,'shelf',1,1)",
		"INSERT INTO item(id,user_id,title,store_id) VALUES(1,1,'own',NULL),(2,2,'shared',1),(3,2,'hidden',NULL)",
		"INSERT INTO item(id,user_id,title,deleted_at) VALUES(4,1,'deleted','2026-01-01')",
		"INSERT INTO code(code,user_id,item_id) VALUES('barcode-a',1,1),('barcode-a',2,2),('barcode-a',1,3),('barcode-a',1,4),('barcode-a',1,1),('barcode-b',1,1),('barcode-b',2,3)",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	list, total, err := d.CodeConflicts(ctx, 1, 25, 0)
	if err != nil || total != 1 || len(list) != 1 || list[0].Code != "barcode-a" || len(list[0].Items) != 2 || list[0].Items[0].ID != 1 || list[0].Items[1].ID != 2 {
		t.Fatal(list, total, err)
	}
	list, total, err = d.CodeConflicts(ctx, 1, 1, 1)
	if err != nil || total != 1 || len(list) != 0 {
		t.Fatal(list, total, err)
	}
}
