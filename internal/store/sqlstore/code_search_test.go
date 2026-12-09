package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestCodeSearchSQLite(t *testing.T) {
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
		"INSERT INTO item(id,user_id,title) VALUES(1,1,'Item A'),(2,1,'Item B'),(3,2,'Private')",
		"INSERT INTO label_list(id,user_id,title) VALUES(1,1,'Blank labels')",
		"INSERT INTO code(code,user_id,item_id) VALUES('duplicate-code',1,1),('duplicate-code',1,2),('duplicate-code',1,3),('0123456789abcdef0123456789abcdef',1,1)",
		"INSERT INTO code(code,user_id,label_list_id) VALUES('blank-label-code',1,1)",
		"INSERT INTO stock_operation(id,user_id,direction,created_at) VALUES(1,1,'replenish','2026-01-01 10:00:00')",
		"INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity) VALUES(1,1,1,'Item A',1)",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	x, err := d.SearchCode(ctx, 1, "duplicate-code")
	if err != nil || x["ambiguous"] != true {
		t.Fatal(x, err)
	}
	m := x["matches"].([]map[string]any)
	if len(m) != 2 || m[0]["payload"].(map[string]any)["id"] != int64(1) {
		t.Fatal(m)
	}
	x, err = d.SearchCode(ctx, 1, "01234567-89AB-CDEF-0123-456789ABCDEF")
	if err != nil || x["data"].(map[string]any)["type"] != "item" {
		t.Fatal(x, err)
	}
	x, err = d.SearchCode(ctx, 1, "blank-label-code")
	if err != nil || x["blank"] != true || x["label_set"].(map[string]any)["id"] != int64(1) {
		t.Fatal(x, err)
	}
	if _, err = d.SearchCode(ctx, 2, "blank-label-code"); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
}
