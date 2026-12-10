package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"reflect"
	"testing"
)

func TestOptionsSQLite(t *testing.T) {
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
	o, err := d.Options(ctx, 1)
	if err != nil || !reflect.DeepEqual(o, store.Defaults()) {
		t.Fatal(o, err)
	}
	menu := []string{"item", "warehouse"}
	theme := "dark"
	o, err = d.SaveOptions(ctx, 1, store.OptionPatch{MenuOrder: &menu, Theme: &theme}, "", "")
	if err != nil || o.Theme != "dark" {
		t.Fatal(o, err)
	}
	locale := "en"
	o, err = d.SaveOptions(ctx, 1, store.OptionPatch{Locale: &locale}, "", "")
	if err != nil || !reflect.DeepEqual(o.MenuOrder, menu) || o.Theme != "dark" || o.Locale != "en" {
		t.Fatal(o, err)
	}
	if _, err = d.SaveOptions(ctx, 1, store.OptionPatch{Locale: &locale}, "", ""); err != nil {
		t.Fatal(err)
	}
	var n int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log").Scan(&n); err != nil || n != 2 {
		t.Fatal(n, err)
	}
	o, err = d.Options(ctx, 2)
	if err != nil || !reflect.DeepEqual(o, store.Defaults()) {
		t.Fatal("owner isolation", o, err)
	}
}
