package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestDictionarySQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO \"user\"(id,name,email) VALUES (1,'A','a@a.test'),(2,'B','b@b.test')"); err != nil {
		t.Fatal(err)
	}
	title := "Цвет"
	if _, err = d.SaveDictionary(ctx, 1, 0, &title, []string{"Красный", "Красный"}, "", ""); !errors.Is(err, store.ErrDuplicateValue) {
		t.Fatal(err)
	}
	var n int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM dictionary").Scan(&n); err != nil || n != 0 {
		t.Fatal("atomic create", n, err)
	}
	x, err := d.SaveDictionary(ctx, 1, 0, &title, []string{"Красный", "Синий"}, "", "")
	if err != nil || x.ValuesCount != 2 || x.Values == nil {
		t.Fatal(x, err)
	}
	if _, err = d.Dictionary(ctx, 2, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	v := (*x.Values)[0]
	newTitle := "Зелёный"
	if _, err = d.SaveDictionaryValue(ctx, 2, x.ID, v.ID, &newTitle, "", ""); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("cross owner", err)
	}
	y, err := d.SaveDictionary(ctx, 1, 0, &newTitle, nil, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.SaveDictionaryValue(ctx, 1, y.ID, v.ID, &newTitle, "", ""); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("cross dictionary", err)
	}
	if _, err = d.SaveDictionaryValue(ctx, 1, x.ID, v.ID, &newTitle, "", ""); err != nil {
		t.Fatal(err)
	}
	if err = d.DeleteDictionary(ctx, 1, x.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Dictionary(ctx, 1, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM dictionary_value WHERE dictionary_id=? AND deleted_at IS NULL", x.ID).Scan(&n); err != nil || n != 0 {
		t.Fatal("child soft deletion", n, err)
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log").Scan(&n); err != nil || n != 8 {
		t.Fatal("audit", n, err)
	}
}
