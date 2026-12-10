package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestPropertySQLite(t *testing.T) {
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
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO unit(id,user_id,title_short,title_full) VALUES(1,1,'кг','килограмм'),(2,2,'м','метр')"); err != nil {
		t.Fatal(err)
	}
	title, kind := "Масса", "float"
	unit, other := int64(1), int64(2)
	p := store.PropertyPatch{Title: &title, Type: &kind, Unit: store.NullableID{Present: true, Value: &other}}
	var ref *store.PropertyReferenceError
	if _, err = d.SaveProperty(ctx, 1, 0, p, "", ""); !errors.As(err, &ref) {
		t.Fatal("cross owner ref", err)
	}
	p.Unit.Value = &unit
	x, err := d.SaveProperty(ctx, 1, 0, p, "", "")
	if err != nil || x.Unit == nil || x.Unit["title_short"] != "кг" {
		t.Fatal(x, err)
	}
	if _, err = d.SaveProperty(ctx, 1, 0, p, "", ""); !errors.Is(err, store.ErrDuplicateProperty) {
		t.Fatal(err)
	}
	if _, err = d.Property(ctx, 2, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.DeleteUnit(ctx, 1, unit, "", ""); err != nil {
		t.Fatal(err)
	}
	x, err = d.Property(ctx, 1, x.ID)
	if err != nil || x.Unit["deleted"] != true {
		t.Fatal("deleted reference missing", x, err)
	}
	textType := "string"
	x, err = d.SaveProperty(ctx, 1, x.ID, store.PropertyPatch{Type: &textType}, "", "")
	if err != nil || x.Type != "string" {
		t.Fatal(x, err)
	}
	if err = d.DeleteProperty(ctx, 1, x.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Property(ctx, 1, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
}
