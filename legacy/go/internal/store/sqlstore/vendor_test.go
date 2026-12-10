package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestVendorSQLite(t *testing.T) {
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
	title, desc := "Maker", "description"
	v, err := d.SaveVendor(ctx, 1, 0, store.VendorPatch{Title: &title, DescriptionPresent: true, Description: &desc}, "", "")
	if err != nil || v.Description == nil || *v.Description != desc {
		t.Fatal(v, err)
	}
	if _, err = d.SaveVendor(ctx, 1, 0, store.VendorPatch{Title: &title}, "", ""); !errors.Is(err, store.ErrDuplicateVendor) {
		t.Fatal(err)
	}
	if _, err = d.Vendor(ctx, 2, v.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SaveVendor(ctx, 2, v.ID, store.VendorPatch{Title: &title}, "", ""); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SaveVendor(ctx, 2, 0, store.VendorPatch{Title: &title}, "", ""); err != nil {
		t.Fatal(err)
	}
	v, err = d.SaveVendor(ctx, 1, v.ID, store.VendorPatch{DescriptionPresent: true}, "", "")
	if err != nil || v.Description != nil {
		t.Fatal(v, err)
	}
	if err = d.DeleteVendor(ctx, 1, v.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Vendor(ctx, 1, v.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SaveVendor(ctx, 1, 0, store.VendorPatch{Title: &title}, "", ""); err != nil {
		t.Fatal(err)
	}
	var count int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log WHERE owner_id=1 AND action LIKE 'vendor.%'").Scan(&count); err != nil || count != 4 {
		t.Fatal(count, err)
	}
}
