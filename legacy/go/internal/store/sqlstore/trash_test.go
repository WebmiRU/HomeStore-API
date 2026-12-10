package sqlstore

import (
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestTrashSQLite(t *testing.T) {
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
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO unit(id,user_id,title_short,title_full,deleted_at) VALUES(1,1,'mm','millimeter',CURRENT_TIMESTAMP),(2,2,'mm','foreign',CURRENT_TIMESTAMP),(3,1,'mm','new',NULL)"); err != nil {
		t.Fatal(err)
	}
	counts, err := d.TrashCounts(ctx, 1)
	if err != nil || len(counts) != 13 || counts["unit"] != 1 {
		t.Fatal(counts, err)
	}
	list, total, err := d.TrashList(ctx, 1, "unit", 50, 0)
	if err != nil || total != 1 || len(list) != 1 || list[0].ID != 1 {
		t.Fatal(list, total, err)
	}
	n, failed, err := d.TrashRestore(ctx, 1, "unit", []int64{1, 2})
	if err != nil || n != 0 || len(failed) != 1 {
		t.Fatal(n, failed, err)
	}
	if _, err = d.SQL.ExecContext(ctx, "DELETE FROM unit WHERE id=3"); err != nil {
		t.Fatal(err)
	}
	n, failed, err = d.TrashRestore(ctx, 1, "unit", []int64{1, 2, 1})
	if err != nil || n != 1 || len(failed) != 0 {
		t.Fatal(n, failed, err)
	}
	counts, err = d.TrashCounts(ctx, 2)
	if err != nil || counts["unit"] != 1 {
		t.Fatal(counts, err)
	}
}
