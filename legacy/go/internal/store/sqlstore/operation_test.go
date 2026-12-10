package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/stock"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestOperationAtomicSQLite(t *testing.T) {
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
	n := int64(5)
	x, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Box", Quantity: &n, Codes: []string{"box-code-1"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	_, err = d.ApplyOperation(ctx, 1, "writeoff", nil, []store.OperationInput{{Code: "box-code-1", Quantity: 3}, {Code: "box-code-1", Quantity: 3}}, "", "")
	if err == nil {
		t.Fatal("overdraw accepted")
	}
	x, err = d.Item(ctx, 1, x.ID)
	if err != nil || *x.Quantity != 5 {
		t.Fatal(x, err)
	}
	if _, err = d.ApplyOperation(ctx, 2, "writeoff", nil, []store.OperationInput{{Code: "box-code-1", Quantity: 1}}, "", ""); err == nil {
		t.Fatal("foreign code accepted")
	}
	r, err := d.ApplyOperation(ctx, 1, "writeoff", nil, []store.OperationInput{{Code: "box-code-1", Quantity: 2}, {Code: "box-code-1", Quantity: 1}}, "", "")
	if err != nil || len(r.Rows) != 2 {
		t.Fatal(r, err)
	}
	x, err = d.Item(ctx, 1, x.ID)
	if err != nil || *x.Quantity != 2 {
		t.Fatal(x, err)
	}
	var count int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM audit_log WHERE action='operation.writeoff'").Scan(&count); err != nil || count != 2 {
		t.Fatal(count, err)
	}
	c, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Coded", ReleaseCode: true, Codes: []string{"coded-0001", "coded-0002"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.ApplyOperation(ctx, 1, "writeoff", nil, []store.OperationInput{{Code: "coded-0001"}, {Code: "coded-0002"}}, "", ""); err != nil {
		t.Fatal(err)
	}
	c, err = d.Item(ctx, 1, c.ID)
	if err != nil || *c.Quantity != 0 || len(c.Codes) != 0 {
		t.Fatal(c, err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO property(id,user_id,title,type) VALUES(1,1,'Volume','float')"); err != nil {
		t.Fatal(err)
	}
	raw := "1000"
	n = 2
	b, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Bottle", Quantity: &n, Codes: []string{"bottle-001"}, Properties: []store.ItemPropertyInput{{PropertyID: 1, Values: []store.ItemPropertyValueInput{{Value: &raw}}}}, Partial: []store.ItemPartialInput{{PropertyID: 1, Step: 1, FullReason: true}}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.ApplyOperation(ctx, 1, "writeoff", nil, []store.OperationInput{{Code: "bottle-001", Parts: []store.OperationPart{{PropertyID: 1, Amount: stock.Int(1100)}}}}, "", ""); err != nil {
		t.Fatal(err)
	}
	b, err = d.Item(ctx, 1, b.ID)
	if err != nil || *b.Quantity != 1 || b.Partial[0]["total"] != float64(900) {
		t.Fatal(b, err)
	}
}
