package sqlstore

import (
	"context"
	"errors"
	"fmt"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestContentsTreeSQLite(t *testing.T) {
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
		"INSERT INTO warehouse(id,user_id,title) VALUES(1,1,'Warehouse')",
		"INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(1,1,'Shelf',1,1)",
		"INSERT INTO store(id,user_id,title,parent_id,warehouse_root_id,deleted_at) VALUES(2,1,'Deleted box',1,1,'2026-01-01')",
		"INSERT INTO store(id,user_id,title,parent_id,warehouse_root_id) VALUES(3,1,'Inner box',2,1)",
		"INSERT INTO item(user_id,title,store_id) VALUES(1,'Inner item',3)",
		"INSERT INTO item(user_id,title,store_id,deleted_at) VALUES(1,'Deleted item',1,'2026-01-01')",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	for i := 0; i < 23; i++ {
		if _, err = d.SQL.ExecContext(ctx, "INSERT INTO item(user_id,title,store_id) VALUES(1,?,1)", fmt.Sprintf("Item %02d", i)); err != nil {
			t.Fatal(err)
		}
	}
	x, err := d.Contents(ctx, 1, 1, true)
	if err != nil || x.ItemsTotal != 24 || len(x.Children) != 1 {
		t.Fatal(x, err)
	}
	s := x.Children[0]
	if s.ItemsCount != 23 || s.ItemsHidden != 3 || len(s.Items) != 20 || s.ItemsTotal != 24 || len(s.Children) != 1 || !s.Children[0].Deleted || s.Children[0].Children[0].ItemsTotal != 1 {
		t.Fatal(s)
	}
	list, err := d.ContentsItems(ctx, 1, 1)
	if err != nil || len(list) != 23 {
		t.Fatal(list, err)
	}
	if _, err = d.Contents(ctx, 2, 1, true); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SaveGrant(ctx, 1, 0, 1, 2, []string{"view"}, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Contents(ctx, 2, 1, true); !errors.Is(err, store.ErrForbidden) {
		t.Fatal(err)
	}
	if x, err = d.Contents(ctx, 2, 1, false); err != nil || x.ItemsTotal != 24 {
		t.Fatal(x, err)
	}
}
