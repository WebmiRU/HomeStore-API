package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestItemUpdateSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')", "INSERT INTO property(id,user_id,title,type) VALUES(1,1,'Volume','float')"} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	n := int64(2)
	x, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Box", Quantity: &n, Codes: []string{"item-code-1"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	code := *x.Code
	n = 5
	x, err = d.UpdateItem(ctx, 1, x.ID, store.ItemUpdate{Present: map[string]bool{"quantity": true}, Values: store.ItemCreate{Quantity: &n}}, "", "")
	if err != nil || *x.Quantity != 5 || *x.Code != code || x.Title != "Box" {
		t.Fatal(x, err)
	}
	s, err := d.MovementSummary(ctx, 1, store.MovementFilter{})
	if err != nil || s["replenish"].(map[string]int64)["units"] != 5 {
		t.Fatal(s, err)
	}
	n = 2
	raw := "1000"
	x, err = d.CreateItem(ctx, 1, store.ItemCreate{Title: "Bottle", Quantity: &n, Properties: []store.ItemPropertyInput{{PropertyID: 1, Values: []store.ItemPropertyValueInput{{Value: &raw}}}}, Partial: []store.ItemPartialInput{{PropertyID: 1, Step: 100, FullReason: true}}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	id := x.ID
	raw = "500"
	patch := store.ItemUpdate{Present: map[string]bool{"properties": true}, Values: store.ItemCreate{Properties: []store.ItemPropertyInput{{PropertyID: 1, Values: []store.ItemPropertyValueInput{{Value: &raw}}}}}}
	var prompt *store.NormPrompt
	if _, err = d.UpdateItem(ctx, 1, id, patch, "", ""); !errors.As(err, &prompt) || len(prompt.Rows) != 1 {
		t.Fatal(err)
	}
	x, err = d.Item(ctx, 1, id)
	if err != nil || *x.Quantity != 2 || x.Partial[0]["total"] != float64(2000) {
		t.Fatal(x, err)
	}
	patch.Decisions = map[int64]string{1: "recalculate"}
	x, err = d.UpdateItem(ctx, 1, id, patch, "", "")
	if err != nil || *x.Quantity != 4 || x.Partial[0]["total"] != float64(2000) {
		t.Fatal(x, err)
	}
	n = 3
	if _, err = d.UpdateItem(ctx, 1, id, store.ItemUpdate{Present: map[string]bool{"quantity": true}, Values: store.ItemCreate{Quantity: &n}}, "", ""); !errors.Is(err, store.ErrPartialQuantity) {
		t.Fatal(err)
	}
	if _, err = d.UpdateItem(ctx, 2, id, patch, "", ""); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
}
