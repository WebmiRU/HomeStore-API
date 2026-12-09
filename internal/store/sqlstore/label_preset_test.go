package sqlstore

import (
	"context"
	"errors"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"testing"
)

func TestLabelPresetLifecycleSQLite(t *testing.T) {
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
	list, total, err := d.LabelPresets(ctx, 1, 15, 0)
	if err != nil || total != 1 || list[0]["labels_per_sheet"] != int64(187) {
		t.Fatal(list, total, err)
	}
	sys := list[0]["id"].(int64)
	if _, err = d.SaveLabelPreset(ctx, 1, sys, map[string]any{"title": "Changed"}, "", ""); !errors.Is(err, store.ErrPresetSystem) {
		t.Fatal(err)
	}
	if err = d.DeleteLabelPreset(ctx, 1, sys, "", ""); !errors.Is(err, store.ErrPresetSystem) {
		t.Fatal(err)
	}
	x, err := d.SaveLabelPreset(ctx, 1, 0, map[string]any{"title": "Custom", "cell_width": 95.0, "cell_height": 20.0}, "", "")
	if err != nil || x["labels_per_sheet"] != int64(26) {
		t.Fatal(x, err)
	}
	id := x["id"].(int64)
	if _, err = d.LabelPreset(ctx, 2, id); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	if _, err = d.SaveLabelPreset(ctx, 1, 0, map[string]any{"title": "Custom"}, "", ""); !errors.Is(err, store.ErrPresetTitle) {
		t.Fatal(err)
	}
	x, err = d.SaveLabelPreset(ctx, 1, id, map[string]any{"title": "Renamed", "show_text": false}, "", "")
	if err != nil || x["title"] != "Renamed" || x["show_text"] != false {
		t.Fatal(x, err)
	}
	if _, err = d.SQL.ExecContext(ctx, "INSERT INTO label_list(user_id,title,label_preset_id) VALUES(1,'List',?)", id); err != nil {
		t.Fatal(err)
	}
	if err = d.DeleteLabelPreset(ctx, 1, id, "", ""); err != nil {
		t.Fatal(err)
	}
	var linked int64
	if err = d.SQL.QueryRowContext(ctx, "SELECT label_preset_id FROM label_list WHERE title='List'").Scan(&linked); err != nil || linked != id {
		t.Fatal(linked, err)
	}
	if _, err = d.LabelPreset(ctx, 1, id); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
}
