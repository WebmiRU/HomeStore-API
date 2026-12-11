package sqlstore

import (
	"context"
	"errors"
	"os"
	"testing"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/labelpdf"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func TestPrintJobsSQLite(t *testing.T) {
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
		"INSERT INTO label_list(id,user_id,title,label_preset_id) VALUES(1,1,'My labels',1)",
		"INSERT INTO item(id,user_id,title,title_print) VALUES(1,1,'Item','Print title'),(2,2,'Private','Secret')",
		"INSERT INTO label_list_m2m_item(label_list_id,item_id) VALUES(1,1),(1,2)",
		"INSERT INTO code(code,user_id,item_id,sort) VALUES('item-main',1,1,0),('item-second',1,1,1),('private-code',2,2,0)",
		"INSERT INTO code(code,user_id,label_list_id) VALUES('list-blank',1,1)",
		"INSERT INTO code(code,user_id,created_at) VALUES('orphan-own',1,'2020-01-01'),('orphan-hidden',2,'2020-01-01')",
	} {
		if _, err = d.SQL.ExecContext(ctx, q); err != nil {
			t.Fatal(q, err)
		}
	}
	job, err := d.LabelPrintJob(ctx, 1, 1)
	if err != nil || len(job.Labels) != 2 || job.Labels[0].Code != "item-main" || job.Labels[0].Title != "Print title" {
		t.Fatal(job, err)
	}
	if _, err = d.LabelPrintJob(ctx, 2, 1); !errors.Is(err, store.ErrNotFound) {
		t.Fatal(err)
	}
	o, err := labelpdf.FromMap(job.Options)
	if err != nil {
		t.Fatal(err)
	}
	if _, err = labelpdf.Render(os.DirFS("../../../resources/fonts"), job.Labels, o); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "UPDATE label_list SET print_all_codes=true WHERE id=1"); err != nil {
		t.Fatal(err)
	}
	job, err = d.LabelPrintJob(ctx, 1, 1)
	if err != nil || len(job.Labels) != 3 {
		t.Fatal(job, err)
	}
	job, err = d.OrphanPrintJob(ctx, 1, 365, time.Now())
	if err != nil || job.Total != 1 || len(job.Labels) != 1 || job.Labels[0].Code != "orphan-own" {
		t.Fatal(job, err)
	}
	if err = d.RecordLabelPrint(ctx, 1, 3, "", ""); err != nil {
		t.Fatal(err)
	}
}
