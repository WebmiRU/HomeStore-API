package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestMovementJournalSQLite(t *testing.T) {
	ctx := context.Background()
	d, err := Open(ctx, store.SQLite, "file::memory:?_pragma=foreign_keys(1)")
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	if err = d.MigrateSQLite(ctx); err != nil {
		t.Fatal(err)
	}
	for _, q := range []string{"INSERT INTO \"user\"(id,name,email) VALUES(1,'A','a@a.test'),(2,'B','b@b.test')", "INSERT INTO item(id,user_id,title,quantity) VALUES(1,1,'Box',5),(2,2,'Hidden',3)"} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(err)
		}
	}
	id, owner, before, after := int64(1), int64(1), int64(0), int64(5)
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	movement, err := d.recordMovement(ctx, tx, 1, "replenish", nil, nil, []store.MovementRow{{ItemID: &id, OwnerID: &owner, ItemTitle: "Box", Quantity: 5, Before: &before, After: &after}})
	if err != nil {
		tx.Rollback()
		t.Fatal(err)
	}
	if err = tx.Commit(); err != nil {
		t.Fatal(err)
	}
	m, err := d.Movement(ctx, 1, movement)
	if err != nil || len(m["rows"].([]map[string]any)) != 1 {
		t.Fatal(m, err)
	}
	if _, err = d.Movement(ctx, 2, movement); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	s, err := d.MovementSummary(ctx, 1, store.MovementFilter{})
	if err != nil || s["replenish"].(map[string]int64)["units"] != 5 {
		t.Fatal(s, err)
	}
	list, total, err := d.Movements(ctx, 1, store.MovementFilter{Direction: "writeoff", Limit: 50})
	if err != nil || total != 0 || len(list) != 0 {
		t.Fatal(list, total, err)
	}
	tx, err = d.SQL.BeginTx(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = d.recordMovement(ctx, tx, 1, "writeoff", nil, nil, []store.MovementRow{{ItemID: &id, OwnerID: &owner, ItemTitle: "Box", Quantity: 1}}); err != nil {
		tx.Rollback()
		t.Fatal(err)
	}
	tx.Rollback()
	list, total, err = d.Movements(ctx, 1, store.MovementFilter{})
	if err != nil || total != 1 || len(list) != 1 {
		t.Fatal(list, total, err)
	}
}
