package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"slices"
	"testing"
)

func TestWarehouseAccessSQLite(t *testing.T) {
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
	title := "Дом"
	owner := int64(1)
	w, err := d.SaveWarehouse(ctx, 1, 0, store.WarehousePatch{Title: &title, UserID: &owner}, "", "")
	if err != nil || !w.IsOwner || !w.CanCreate {
		t.Fatal(w, err)
	}
	if _, err = d.Warehouse(ctx, 2, w.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SaveGrant(ctx, 2, 0, w.ID, 3, []string{"edit"}, "", ""); !errors.Is(err, store.ErrForbidden) {
		t.Fatal(err)
	}
	g, err := d.SaveGrant(ctx, 1, 0, w.ID, 2, []string{"edit"}, "", "")
	if err != nil || !slices.Equal(g.Rights, []string{"edit", "view"}) {
		t.Fatal(g, err)
	}
	list, total, err := d.Warehouses(ctx, 2, 15, 0)
	if err != nil || total != 1 || len(list) != 1 || list[0].IsOwner || list[0].CanCreate {
		t.Fatal(list, total, err)
	}
	title = "Обновлён"
	if _, err = d.SaveWarehouse(ctx, 2, w.ID, store.WarehousePatch{Title: &title}, "", ""); err != nil {
		t.Fatal(err)
	}
	other := int64(2)
	if _, err = d.SaveWarehouse(ctx, 2, w.ID, store.WarehousePatch{UserID: &other}, "", ""); !errors.Is(err, store.ErrForbidden) {
		t.Fatal("transfer via edit", err)
	}
	if err = d.DeleteWarehouse(ctx, 2, w.ID, "", ""); !errors.Is(err, store.ErrForbidden) {
		t.Fatal(err)
	}
	g2, err := d.SaveGrant(ctx, 1, 0, w.ID, 2, []string{"delete"}, "", "")
	if err != nil || g2.ID != g.ID || !slices.Contains(g2.Rights, "edit") || !slices.Contains(g2.Rights, "delete") {
		t.Fatal(g2, err)
	}
	if err = d.DeleteGrant(ctx, 2, g.ID, "", ""); !errors.Is(err, store.ErrForbidden) {
		t.Fatal(err)
	}
	if err = d.DeleteGrant(ctx, 1, g.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Warehouse(ctx, 2, w.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.DeleteWarehouse(ctx, 1, w.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Warehouse(ctx, 1, w.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
}
