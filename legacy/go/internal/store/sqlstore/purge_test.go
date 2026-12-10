package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestPurgeSQLite(t *testing.T) {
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
		"INSERT INTO warehouse(id,user_id,title,deleted_at) VALUES(1,1,'Warehouse',CURRENT_TIMESTAMP)",
		"INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id,deleted_at) VALUES(1,1,'Shelf',1,1,CURRENT_TIMESTAMP)",
		"INSERT INTO store(id,user_id,title,parent_id,warehouse_root_id) VALUES(2,2,'Foreign',1,1)",
		"INSERT INTO item(id,user_id,title,store_id) VALUES(1,1,'Item',1)",
		"INSERT INTO label_list(id,user_id,title,deleted_at) VALUES(1,1,'Labels',CURRENT_TIMESTAMP)",
		"INSERT INTO code(code,user_id,label_list_id) VALUES('label-code',1,1)",
		"INSERT INTO unit(id,user_id,title_short,title_full,deleted_at) VALUES(1,1,'mm','millimeter',CURRENT_TIMESTAMP),(2,2,'mm','foreign',CURRENT_TIMESTAMP),(3,1,'cm','active',NULL)",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(q, err)
		}
	}
	if _, err = d.TrashPurge(ctx, 1, "user", []int64{1}); !errors.Is(err, store.ErrForbidden) {
		t.Fatal(err)
	}
	if _, err = d.TrashPurge(ctx, 1, "store", []int64{1}); !errors.Is(err, store.ErrForbidden) {
		t.Fatal(err)
	}
	titles, err := d.TrashPurge(ctx, 1, "unit", []int64{1, 2, 3, 1})
	if err != nil || len(titles) != 1 || titles[0] != "mm — millimeter" {
		t.Fatal(titles, err)
	}
	if titles, err = d.TrashPurge(ctx, 1, "warehouse", []int64{1}); err != nil || len(titles) != 1 {
		t.Fatal(titles, err)
	}
	if titles, err = d.TrashPurge(ctx, 1, "label-list", []int64{1}); err != nil || len(titles) != 1 {
		t.Fatal(titles, err)
	}
	var count int
	for _, q := range []string{"SELECT count(*) FROM store WHERE warehouse_root_id IS NULL AND warehouse_id IS NULL", "SELECT count(*) FROM unit", "SELECT count(*) FROM code WHERE label_list_id IS NULL", "SELECT count(*) FROM item WHERE store_id=1"} {
		if err = d.SQL.QueryRowContext(ctx, q).Scan(&count); err != nil || count == 0 {
			t.Fatal(q, count, err)
		}
	}
	if _, err = d.SQL.ExecContext(ctx, "UPDATE store SET user_id=1 WHERE id=2"); err != nil {
		t.Fatal(err)
	}
	if titles, err = d.TrashPurge(ctx, 1, "store", []int64{1}); err != nil || len(titles) != 1 {
		t.Fatal(titles, err)
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM item WHERE store_id IS NULL").Scan(&count); err != nil || count != 1 {
		t.Fatal(count, err)
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM store").Scan(&count); err != nil || count != 0 {
		t.Fatal(count, err)
	}
}
