package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestItemReadSQLite(t *testing.T) {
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
		"INSERT INTO category(id,user_id,title,parent_id) VALUES(1,1,'Root',NULL),(2,1,'Child',1)",
		"INSERT INTO item(id,user_id,title,category_id,quantity,partial_writeoff) VALUES(1,1,'Bottle',2,2,1),(2,2,'Private',1,5,0)",
		"INSERT INTO unit(id,user_id,title_short,title_full) VALUES(1,1,'мл','миллилитр')",
		"INSERT INTO property(id,user_id,title,type,unit_id) VALUES(1,1,'Volume','float',1)",
		"INSERT INTO item_property(item_id,property_id,value,sort) VALUES(1,1,'1000',0)",
		"INSERT INTO item_partial_property(item_id,property_id,step) VALUES(1,1,100)",
		"INSERT INTO item_partial_remaining(item_id,property_id,remaining) VALUES(1,1,800)",
		"INSERT INTO code(code,user_id,item_id,sort) VALUES('secondary',1,1,1),('primary',1,1,0)",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	x, err := d.Item(ctx, 1, 1)
	if err != nil || x.Code == nil || *x.Code != "primary" || len(x.Properties) != 1 || len(x.Partial) != 1 || x.Partial[0]["total"] != float64(1800) {
		t.Fatal(x, err)
	}
	if _, err = d.Item(ctx, 1, 2); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	category := int64(1)
	list, total, err := d.Items(ctx, 1, store.ItemFilter{CategoryID: &category, Limit: 10})
	if err != nil || total != 1 || len(list) != 1 || list[0].Detail || list[0].Partial[0]["total"] != float64(1800) {
		t.Fatal(list, total, err)
	}
	if _, exists := list[0].Partial[0]["step"]; exists {
		t.Fatal("list must use compact partial block")
	}
}
