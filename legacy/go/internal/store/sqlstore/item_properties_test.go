package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestItemPropertiesTransactionSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{
		"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')",
		"INSERT INTO item(id,user_id,title) VALUES(1,1,'item')",
		"INSERT INTO property(id,user_id,title,type) VALUES(1,1,'own','int'),(2,2,'other','int')",
		"INSERT INTO item_property(item_id,property_id,value) VALUES(1,1,'5')",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	raw := "007"
	duplicate := "+7"
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	values, err := d.normalizeItemProperties(ctx, tx, 1, []store.ItemPropertyInput{{PropertyID: 1, Values: []store.ItemPropertyValueInput{{Value: &raw}, {Value: &duplicate}}}})
	if err != nil || len(values) != 1 {
		tx.Rollback()
		t.Fatal(values, err)
	}
	if err = d.replaceItemProperties(ctx, tx, 1, values); err != nil {
		tx.Rollback()
		t.Fatal(err)
	}
	if err = tx.Commit(); err != nil {
		t.Fatal(err)
	}
	var count int
	var text string
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*),max(value) FROM item_property WHERE item_id=1").Scan(&count, &text); err != nil || count != 1 || text != "007" {
		t.Fatal(count, text, err)
	}
	tx, err = d.SQL.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	_, err = d.normalizeItemProperties(ctx, tx, 1, []store.ItemPropertyInput{{PropertyID: 2, Values: []store.ItemPropertyValueInput{{Value: &raw}}}})
	var invalid *store.ItemPropertyValidation
	if !errors.As(err, &invalid) {
		tx.Rollback()
		t.Fatal(err)
	}
	tx.Rollback()
	if err = d.SQL.QueryRowContext(ctx, "SELECT value FROM item_property WHERE item_id=1").Scan(&text); err != nil || text != "007" {
		t.Fatal(text, err)
	}
	tx, err = d.SQL.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	if err = d.replaceItemProperties(ctx, tx, 1, []store.ItemPropertyValue{{PropertyID: 999, Value: &raw}}); err == nil {
		tx.Rollback()
		t.Fatal("missing FK error")
	}
	tx.Rollback()
	if err = d.SQL.QueryRowContext(ctx, "SELECT value FROM item_property WHERE item_id=1").Scan(&text); err != nil || text != "007" {
		t.Fatal("rollback lost original value", text, err)
	}
}
