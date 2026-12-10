package backup

import (
	"bytes"
	"context"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store/sqlstore"
	"path/filepath"
	"testing"
)

func TestSQLiteBackupRestore(t *testing.T) {
	ctx := context.Background()
	cfg := appconfig.Default()
	root := t.TempDir()
	dsn, e := cfg.DSN(root)
	if e != nil {
		t.Fatal(e)
	}
	db, e := sqlstore.Open(ctx, store.SQLite, dsn)
	if e != nil {
		t.Fatal(e)
	}
	defer db.Close()
	if e = db.MigrateSQLite(ctx); e != nil {
		t.Fatal(e)
	}
	blobs, e := media.OpenLocal(filepath.Join(root, "images-old"))
	if e != nil {
		t.Fatal(e)
	}
	defer blobs.Close()
	svg := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>`)
	im, e := media.Inspect(svg)
	if e != nil {
		t.Fatal(e)
	}
	if e = blobs.Put(ctx, im.Path, svg, im.MIME); e != nil {
		t.Fatal(e)
	}
	exec := func(q string, args ...any) {
		t.Helper()
		if _, e := db.SQL.ExecContext(ctx, q, args...); e != nil {
			t.Fatal(e)
		}
	}
	exec("INSERT INTO image(id,path,sha256,mime) VALUES(5,?,?,?)", im.Path, im.Hash, im.MIME)
	exec("INSERT INTO \"user\"(id,name,email,avatar_id) VALUES(7,'Original','test@example.test',5)")
	exec("INSERT INTO warehouse(id,user_id,title) VALUES(10,7,'Warehouse')")
	exec("INSERT INTO store(id,title,user_id,warehouse_id,warehouse_root_id) VALUES(11,'Shelf',7,10,10)")
	exec("INSERT INTO item(id,title,store_id,user_id,quantity) VALUES(20,'Гайка',11,7,30)")
	exec("INSERT INTO user_token(id,user_id,token) VALUES(2,7,'fixture-token')")
	cfg.Database.Postgres.Password = "db-secret"
	cfg.S3 = []appconfig.S3{{ID: "fixture", SecretKey: "s3-secret"}}
	var buf bytes.Buffer
	m, e := Create(ctx, db.SQL, "sqlite", blobs, cfg, Options{IncludeImages: true, IncludeConfig: true, IncludeDBCredentials: true}, &buf)
	if e != nil {
		t.Fatal(e)
	}
	if m.ImageCount != 1 {
		t.Fatal(m.ImageCount)
	}
	a, e := Open(bytes.NewReader(buf.Bytes()), int64(buf.Len()))
	if e != nil {
		t.Fatal(e)
	}
	if a.Config == nil || a.Config.Database.Postgres.Password != "db-secret" || a.Config.S3[0].SecretKey != "" {
		t.Fatal("incorrect credential redaction")
	}
	exec("UPDATE item SET quantity=99 WHERE id=20")
	dest, e := media.OpenLocal(filepath.Join(root, "images-new"))
	if e != nil {
		t.Fatal(e)
	}
	defer dest.Close()
	if e = Restore(ctx, db.SQL, "sqlite", dest, a); e != nil {
		t.Fatal(e)
	}
	var qty int64
	if e = db.SQL.QueryRowContext(ctx, "SELECT quantity FROM item WHERE id=20").Scan(&qty); e != nil || qty != 30 {
		t.Fatal(qty, e)
	}
	b, e := dest.Get(ctx, im.Path)
	if e != nil || !bytes.Equal(b, svg) {
		t.Fatal("missing restored image", e)
	}
	var n int
	if e = db.SQL.QueryRowContext(ctx, "SELECT count(*) FROM user_token WHERE revoked_at IS NOT NULL AND token<>'fixture-token'").Scan(&n); e != nil || n != 1 {
		t.Fatal(n, e)
	}
	// Invalid references must roll back the entire replacement.
	bad := "99999"
	a.Data["item"].Rows[0][index(a.Data["item"].Columns, "store_id")] = &bad
	exec("UPDATE item SET quantity=88 WHERE id=20")
	if e = Restore(ctx, db.SQL, "sqlite", dest, a); e == nil {
		t.Fatal("bad restore accepted")
	}
	if e = db.SQL.QueryRowContext(ctx, "SELECT quantity FROM item WHERE id=20").Scan(&qty); e != nil || qty != 88 {
		t.Fatal("rollback failed", qty, e)
	}
	var plain bytes.Buffer
	if _, e = Create(ctx, db.SQL, "sqlite", nil, cfg, Options{}, &plain); e != nil {
		t.Fatal(e)
	}
	a, e = Open(bytes.NewReader(plain.Bytes()), int64(plain.Len()))
	if e != nil || a.Config != nil || a.Manifest.ImageCount != 0 {
		t.Fatal("invalid text-only backup", e)
	}
}
