package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestCategorySQLite(t *testing.T) {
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
	title := "Root"
	a, err := d.SaveCategory(ctx, 1, 0, store.CategoryPatch{Title: &title}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.SaveCategory(ctx, 1, 0, store.CategoryPatch{Title: &title}, "", ""); !errors.Is(err, store.ErrDuplicateCategory) {
		t.Fatal(err)
	}
	b, err := d.SaveCategory(ctx, 1, 0, store.CategoryPatch{Title: &title, Parent: store.NullableID{Present: true, Value: &a.ID}}, "", "")
	if err != nil || b.ParentID == nil || *b.ParentID != a.ID {
		t.Fatal(b, err)
	}
	if _, err = d.SaveCategory(ctx, 1, a.ID, store.CategoryPatch{Parent: store.NullableID{Present: true, Value: &b.ID}}, "", ""); !errors.Is(err, store.ErrCategoryCycle) {
		t.Fatal(err)
	}
	if _, err = d.SaveCategory(ctx, 2, 0, store.CategoryPatch{Title: &title, Parent: store.NullableID{Present: true, Value: &a.ID}}, "", ""); err == nil {
		t.Fatal("cross owner accepted")
	}
	if _, err = d.SaveCategory(ctx, 1, 0, store.CategoryPatch{Title: &title, Parent: store.NullableID{Present: true, Value: &b.ID}, Images: []store.ImageAttach{{ID: 999}}}, "", ""); err == nil {
		t.Fatal("bad image accepted")
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO item(user_id,title,category_id) VALUES(1,'own',?),(2,'hidden',?)", a.ID, a.ID); err != nil {
		t.Fatal(err)
	}
	c, err := d.Category(ctx, 1, a.ID)
	if err != nil || c.ItemsCount != 1 {
		t.Fatal(c, err)
	}
	if err = d.DeleteCategory(ctx, 1, a.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Category(ctx, 1, b.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	var count int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM item WHERE category_id=?", a.ID).Scan(&count); err != nil || count != 2 {
		t.Fatal(count, err)
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log WHERE action='category.deleted'").Scan(&count); err != nil || count != 2 {
		t.Fatal(count, err)
	}
}
