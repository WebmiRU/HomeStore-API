package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestPropertyGroupSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO \"user\" (id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')"); err != nil {
		t.Fatal(err)
	}
	title := "Размер"
	g, err := d.SaveGroup(ctx, 1, 0, &title, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.SaveGroup(ctx, 1, 0, &title, "", ""); !errors.Is(err, store.ErrDuplicateGroup) {
		t.Fatal(err)
	}
	if _, err = d.Group(ctx, 2, g.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO property(user_id,group_id) VALUES(1,?)", g.ID); err != nil {
		t.Fatal(err)
	}
	list, total, err := d.Groups(ctx, 1, 0, 0)
	if err != nil || total != 1 || len(list) != 1 || list[0].User != nil || list[0].PropertiesCount == nil || *list[0].PropertiesCount != 1 {
		t.Fatal(list, total, err)
	}
	newTitle := "Габариты"
	if _, err = d.SaveGroup(ctx, 1, g.ID, &newTitle, "", ""); err != nil {
		t.Fatal(err)
	}
	if err = d.DeleteGroup(ctx, 1, g.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Group(ctx, 1, g.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	var id int64
	if err = d.SQL.QueryRowContext(ctx, "SELECT group_id FROM property WHERE user_id=1").Scan(&id); err != nil || id != g.ID {
		t.Fatal(id, err)
	}
	var n int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log").Scan(&n); err != nil || n != 3 {
		t.Fatal(n, err)
	}
}
