package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestItemCreateAndDeleteSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')", "INSERT INTO property(id,user_id,title,type) VALUES(1,1,'Volume','float')", "INSERT INTO code(code,user_id,label_list_id) VALUES('free-label-1',1,999)"} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	n := int64(2)
	raw := "1000"
	in := store.ItemCreate{Title: "Bottle", Quantity: &n, Codes: []string{"free-label-1"}, Properties: []store.ItemPropertyInput{{PropertyID: 1, Values: []store.ItemPropertyValueInput{{Value: &raw}}}}, Partial: []store.ItemPartialInput{{PropertyID: 1, Step: 100, FullReason: true}}}
	x, err := d.CreateItem(ctx, 1, in, "", "")
	if err != nil || x.Quantity == nil || *x.Quantity != 2 || x.Partial[0]["total"] != float64(2000) {
		t.Fatal(x, err)
	}
	var label int64
	if err = d.SQL.QueryRowContext(ctx, "SELECT label_list_id FROM code WHERE item_id=?", x.ID).Scan(&label); err != nil || label != 999 {
		t.Fatal(label, err)
	}
	rows, total, err := d.Movements(ctx, 1, store.MovementFilter{})
	if err != nil || total != 1 || len(rows) != 1 {
		t.Fatal(rows, total, err)
	}
	m := rows[0]["rows"].([]map[string]any)[0]
	if m["quantity"] != int64(0) || m["is_partial"] != true {
		t.Fatal(m)
	}
	bad := in
	bad.Title = "Rollback"
	bad.Codes = []string{"rollback-code"}
	bad.Images = []store.ImageAttach{{ID: 999}}
	if _, err = d.CreateItem(ctx, 1, bad, "", ""); err == nil {
		t.Fatal("missing image accepted")
	}
	var count int
	for _, q := range []string{"SELECT count(*) FROM item WHERE title='Rollback'", "SELECT count(*) FROM code WHERE code='rollback-code'"} {
		if err = d.SQL.QueryRowContext(ctx, q).Scan(&count); err != nil || count != 0 {
			t.Fatal(q, count, err)
		}
	}
	coded, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Coded", Quantity: &n, ReleaseCode: true, Codes: []string{"coded-one", "coded-one", "coded-two", "coded-three"}}, "", "")
	if err != nil || coded.Quantity == nil || *coded.Quantity != 3 || len(coded.Codes) != 3 {
		t.Fatal(coded, err)
	}
	if err = d.DeleteItem(ctx, 2, x.ID, "", ""); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.DeleteItem(ctx, 1, x.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.Item(ctx, 1, x.ID); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM stock_operation_item WHERE item_id=?", x.ID).Scan(&count); err != nil || count != 1 {
		t.Fatal(count, err)
	}
}
