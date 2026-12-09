package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestLabelListSQLite(t *testing.T) {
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
	preset := int64(1)
	title := "Test list"
	x, err := d.SaveLabelList(ctx, 1, 0, store.LabelListPatch{Title: &title, Preset: store.NullableID{Present: true, Value: &preset}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	id := x.Data["id"].(int64)
	item, err := d.CreateItem(ctx, 1, store.ItemCreate{Title: "Item", Codes: []string{"label-item-code"}}, "", "")
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 2; i++ {
		if err = d.ChangeLabelListLink(ctx, 1, id, "item", item.ID, true); err != nil {
			t.Fatal(err)
		}
	}
	x, err = d.LabelList(ctx, 1, id)
	if err != nil || len(x.Items) != 1 || x.Items[0].ID != item.ID {
		t.Fatal(x, err)
	}
	if err = d.ChangeLabelListLink(ctx, 2, id, "item", item.ID, false); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if err = d.ChangeLabelListLink(ctx, 1, id, "item", item.ID, false); err != nil {
		t.Fatal(err)
	}
	x, err = d.LabelList(ctx, 1, id)
	if err != nil || len(x.Items) != 0 {
		t.Fatal(x, err)
	}
	blank, err := d.BlankLabelList(ctx, 1, preset, "", "")
	if err != nil || blank.Data["codes_count"] != int64(187) {
		t.Fatal(blank, err)
	}
	bid := blank.Data["id"].(int64)
	var code string
	if err = d.SQL.QueryRowContext(ctx, "SELECT code FROM code WHERE label_list_id=? ORDER BY id LIMIT 1", bid).Scan(&code); err != nil || len(code) != 32 {
		t.Fatal(code, err)
	}
	match, err := d.SearchCode(ctx, 1, code)
	if err != nil || match["blank"] != true || match["label_set"].(map[string]any)["id"] != bid {
		t.Fatal(match, err)
	}
	if err = d.DeleteLabelList(ctx, 1, bid, "", ""); err != nil {
		t.Fatal(err)
	}
	var count int
	if err = d.SQL.QueryRowContext(ctx, "SELECT count(*) FROM code WHERE label_list_id=?", bid).Scan(&count); err != nil || count != 187 {
		t.Fatal(count, err)
	}
}
