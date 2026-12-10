package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestCategoryPropertiesSQLite(t *testing.T) {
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
		`INSERT INTO "user"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')`,
		`INSERT INTO category(id,user_id,title,parent_id) VALUES(1,1,'root',NULL),(2,1,'child',1),(3,1,'outside',NULL)`,
		`INSERT INTO property(id,user_id,title,type) VALUES(1,1,'own','int'),(2,1,'hidden','int'),(3,2,'foreign','int'),(4,1,'unrelated','int')`,
		`INSERT INTO item(id,user_id,title,category_id) VALUES(1,1,'own',2),(2,2,'hidden',1),(3,1,'outside',3)`,
		`INSERT INTO item_property(item_id,property_id,value) VALUES(1,1,'5'),(1,1,'6'),(2,2,'9'),(1,3,'7'),(3,4,'1')`,
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	list, err := d.CategoryProperties(ctx, 1, 1)
	if err != nil || len(list) != 1 || list[0].ID != 1 || list[0].User != nil || list[0].ValuesCount != nil {
		t.Fatal(list, err)
	}
	if _, err = d.CategoryProperties(ctx, 2, 1); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.DeleteCategory(ctx, 1, 2, "", ""); err != nil {
		t.Fatal(err)
	}
	list, err = d.CategoryProperties(ctx, 1, 1)
	if err != nil || len(list) != 0 {
		t.Fatal(list, err)
	}
}
