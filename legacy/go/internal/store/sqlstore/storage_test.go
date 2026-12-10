package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/google/uuid"
	"testing"
)

func TestStorageSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test'),(3,'C','c@c.test')"); err != nil {
		t.Fatal(err)
	}
	title := "Home"
	owner := int64(1)
	w, err := d.SaveWarehouse(ctx, 1, 0, store.WarehousePatch{Title: &title, UserID: &owner}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	w2, err := d.SaveWarehouse(ctx, 1, 0, store.WarehousePatch{Title: &title, UserID: &owner}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	_, err = d.SaveGrant(ctx, 1, 0, w.ID, 2, []string{"create", "edit"}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	title = "Shelf"
	x, err := d.SaveStorage(ctx, 1, 0, store.StoragePatch{Title: &title, Warehouse: store.NullableID{Present: true, Value: &w.ID}}, "", "")
	if err != nil || x.Code == nil {
		t.Fatal(x, err)
	}
	u, err := uuid.Parse(*x.Code)
	if err != nil || u.Version() != 7 {
		t.Fatal(u, err)
	}
	if _, err = d.Storage(ctx, 3, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	title = "Box"
	explicit := "storage-code-1"
	y, err := d.SaveStorage(ctx, 2, 0, store.StoragePatch{Title: &title, Parent: store.NullableID{Present: true, Value: &x.ID}, Code: store.NullableString{Present: true, Value: &explicit}}, "", "")
	if err != nil || y.RootID == nil || *y.RootID != w.ID || len(y.Parents) != 1 {
		t.Fatal(y, err)
	}
	if _, err = d.SaveStorage(ctx, 1, 0, store.StoragePatch{Title: &title, Code: store.NullableString{Present: true, Value: &explicit}}, "", ""); !errors.Is(err, store.ErrCodeStoreConflict) {
		t.Fatal(err)
	}
	if _, err = d.SaveStorage(ctx, 1, x.ID, store.StoragePatch{Parent: store.NullableID{Present: true, Value: &y.ID}, Warehouse: store.NullableID{Present: true}}, "", ""); !errors.Is(err, store.ErrStoreCycle) {
		t.Fatal(err)
	}
	if _, err = d.SaveStorage(ctx, 2, x.ID, store.StoragePatch{Warehouse: store.NullableID{Present: true, Value: &w2.ID}}, "", ""); err == nil {
		t.Fatal("unauthorized destination")
	}
	if _, err = d.SaveStorage(ctx, 1, x.ID, store.StoragePatch{Warehouse: store.NullableID{Present: true, Value: &w2.ID}}, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Storage(ctx, 2, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal("stale grant", err)
	}
	y, err = d.Storage(ctx, 1, y.ID)
	if err != nil || y.RootID == nil || *y.RootID != w2.ID {
		t.Fatal(y, err)
	}
	y, err = d.SaveStorage(ctx, 1, y.ID, store.StoragePatch{Code: store.NullableString{Present: true}}, "", "")
	if err != nil || y.Code != nil {
		t.Fatal(y, err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO item(user_id,title,store_id) VALUES(1,'item',?)", y.ID); err != nil {
		t.Fatal(err)
	}
	if err = d.DeleteStorage(ctx, 1, y.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Storage(ctx, 1, y.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	var count int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM item WHERE store_id=? AND deleted_at IS NULL", y.ID).Scan(&count); err != nil || count != 1 {
		t.Fatal(count, err)
	}
}
