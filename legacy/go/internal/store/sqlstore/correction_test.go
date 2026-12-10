package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestMixedCorrectionAndReverseSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test')"); err != nil {
		t.Fatal(err)
	}
	n := int64(10)
	a, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "A", Quantity: &n}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	b, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "B", Quantity: &n}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	q1, q2 := int64(5), int64(13)
	r, err := d.CorrectStock(ctx, 1, nil, []store.CorrectionInput{{ItemID: a.ID, Quantity: &q1}, {ItemID: b.ID, Quantity: &q2}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if r["direction"] != "writeoff" {
		t.Fatal(r)
	}
	rows := r["rows"].([]map[string]any)
	id := r["id"].(int64)
	if len(rows) != 2 {
		t.Fatal(rows)
	}
	if _, err = d.ReverseOperation(ctx, 1, id, nil, []store.ReverseSelection{{RowID: rows[0]["id"].(int64), Quantity: 5}, {RowID: rows[1]["id"].(int64), Quantity: 3}}); err != nil {
		t.Fatal(err)
	}
	a, err = d.Item(ctx, 1, a.ID)
	if err != nil || *a.Quantity != 10 {
		t.Fatal(a, err)
	}
	b, err = d.Item(ctx, 1, b.ID)
	if err != nil || *b.Quantity != 10 {
		t.Fatal(b, err)
	}
}
