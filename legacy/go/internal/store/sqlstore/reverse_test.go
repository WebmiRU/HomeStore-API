package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestReverseAgainstCurrentStockSQLite(t *testing.T) {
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
	x, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Box", Quantity: &n, Codes: []string{"box-code-1"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	o, err := d.ApplyOperation(ctx, 1, "writeoff", nil, []store.OperationInput{{Code: "box-code-1", Quantity: 10}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	id := o.Operation["id"].(int64)
	row := o.Operation["rows"].([]map[string]any)[0]["id"].(int64)
	if _, err = d.ApplyOperation(ctx, 1, "replenish", nil, []store.OperationInput{{Code: "box-code-1", Quantity: 5}}, "", ""); err != nil {
		t.Fatal(err)
	}
	if _, err = d.ReverseOperation(ctx, 1, id, nil, []store.ReverseSelection{{RowID: row, Quantity: 4}}); err != nil {
		t.Fatal(err)
	}
	x, err = d.Item(ctx, 1, x.ID)
	if err != nil || *x.Quantity != 9 {
		t.Fatal(x, err)
	}
	if _, err = d.ReverseOperation(ctx, 1, id, nil, []store.ReverseSelection{{RowID: row, Quantity: 7}}); err == nil {
		t.Fatal("over-return accepted")
	}
	if _, err = d.ReverseOperation(ctx, 1, id, nil, []store.ReverseSelection{{RowID: row, Quantity: 6}}); err != nil {
		t.Fatal(err)
	}
	x, err = d.Item(ctx, 1, x.ID)
	if err != nil || *x.Quantity != 15 {
		t.Fatal(x, err)
	}
	c, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Coded", ReleaseCode: true, Codes: []string{"coded-one"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	o, err = d.ApplyOperation(ctx, 1, "writeoff", nil, []store.OperationInput{{Code: "coded-one"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	id = o.Operation["id"].(int64)
	row = o.Operation["rows"].([]map[string]any)[0]["id"].(int64)
	if _, err = d.ReverseOperation(ctx, 1, id, nil, []store.ReverseSelection{{RowID: row, Quantity: 1}}); err != nil {
		t.Fatal(err)
	}
	c, err = d.Item(ctx, 1, c.ID)
	if err != nil || *c.Quantity != 1 || len(c.Codes) != 1 || c.Codes[0] != "coded-one" {
		t.Fatal(c, err)
	}
}
