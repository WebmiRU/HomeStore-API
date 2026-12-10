package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestSearchSQLite(t *testing.T) {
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
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO item(user_id,title) VALUES(1,'ГАЙКА М8'),(2,'Гайка чужая'),(1,'Болт')"); err != nil {
		t.Fatal(err)
	}
	title := "Коробка: гайка"
	s, err := d.SaveStorage(ctx, 1, 0, store.StoragePatch{Title: &title}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	result, err := d.Search(ctx, 1, "гайка")
	if err != nil || len(result) != 2 {
		t.Fatal(result, err)
	}
	for _, x := range result {
		if x.Payload["title"] == "Гайка чужая" {
			t.Fatal("owner leak")
		}
	}
	if err = d.DeleteStorage(ctx, 1, s.ID, "", ""); err != nil {
		t.Fatal(err)
	}
	result, err = d.Search(ctx, 1, "ГАЙКА")
	if err != nil || len(result) != 1 || result[0].Type != "item" {
		t.Fatal(result, err)
	}
	result, err = d.Search(ctx, 1, "!!!")
	if err != nil || len(result) != 0 {
		t.Fatal(result, err)
	}
}
