package sqlstore

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/appconfig"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/backup"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/media"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/s3store"
	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

func TestPostgres19InitialMigration(t *testing.T) {
	dsn := os.Getenv("HOMESTORE_TEST_POSTGRES_INIT_DSN")
	if dsn == "" {
		t.Skip("set dedicated empty PostgreSQL 19 initialization DSN")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	d, err := Open(ctx, store.Postgres, dsn)
	if err != nil {
		t.Fatal(err)
	}
	defer d.Close()
	var database string
	if err = d.SQL.QueryRowContext(ctx, "SELECT current_database()").Scan(&database); err != nil || database != "homestore_init_test" {
		t.Fatal("initialization test requires the dedicated homestore_init_test database", err)
	}
	if err = d.CheckPostgres(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err = d.SQL.ExecContext(ctx, "CREATE TABLE unrelated_fixture (id integer)"); err != nil {
		t.Fatal(err)
	}
	if err = d.CheckPostgres(ctx); err == nil {
		t.Fatal("unrelated database accepted")
	}
	if err = d.MigratePostgres(ctx); err == nil {
		t.Fatal("unrelated database migrated")
	}
	if _, err = d.SQL.ExecContext(ctx, "DROP TABLE unrelated_fixture"); err != nil {
		t.Fatal("unrelated database modified", err)
	}
	if err = d.MigratePostgres(ctx); err != nil {
		t.Fatal(err)
	}
	if err = d.MigratePostgres(ctx); err != nil {
		t.Fatal("repeat migration", err)
	}
	var version, users, fonts, presets, thumbnails int
	if err = d.SQL.QueryRowContext(ctx, "SELECT (SELECT max(version) FROM homestore_go_migrations), (SELECT count(*) FROM \"user\"), (SELECT count(*) FROM font), (SELECT count(*) FROM label_preset WHERE is_system), (SELECT count(*) FROM thumbnail)").Scan(&version, &users, &fonts, &presets, &thumbnails); err != nil {
		t.Fatal(err)
	}
	if version != 1 || users != 0 || fonts < 70 || presets != 1 || thumbnails != 35 {
		t.Fatalf("unexpected system catalog: version=%d users=%d fonts=%d presets=%d thumbnails=%d", version, users, fonts, presets, thumbnails)
	}
	name, email, password := "Fixture", "init@example.test", "fixture-password"
	u, err := d.BootstrapUser(ctx, store.UserPatch{Name: &name, Email: &email, Password: &password})
	if err != nil {
		t.Fatal("bootstrap", err)
	}
	if _, err = d.BootstrapUser(ctx, store.UserPatch{Name: &name, Email: &email, Password: &password}); !errors.Is(err, store.ErrBootstrapExists) {
		t.Fatal("repeat bootstrap must fail", err)
	}
	n := int64(5)
	code := "pg19-init-test"
	x, err := d.CreateItem(ctx, u.ID, store.ItemCreate{Title: "Гайка М8", Quantity: &n, Codes: []string{code}}, "", "")
	if err != nil {
		t.Fatal("create item", err)
	}
	if _, err = d.ApplyOperation(ctx, u.ID, "writeoff", nil, []store.OperationInput{{Code: code, Quantity: 3}, {Code: code, Quantity: 3}}, "", ""); err == nil {
		t.Fatal("overdraw accepted")
	}
	x, err = d.Item(ctx, u.ID, x.ID)
	if err != nil || x.Quantity == nil || *x.Quantity != 5 {
		t.Fatal("overdraw was not rolled back", x, err)
	}
	// Both writers race for the same five units; only one may commit.
	start := make(chan struct{})
	results := make(chan error, 2)
	for i := 0; i < 2; i++ {
		go func() {
			<-start
			_, e := d.ApplyOperation(ctx, u.ID, "writeoff", nil, []store.OperationInput{{Code: code, Quantity: 3}}, "", "")
			results <- e
		}()
	}
	close(start)
	successes := 0
	for i := 0; i < 2; i++ {
		if e := <-results; e == nil {
			successes++
		} else {
			var validation *store.OperationValidation
			if !errors.As(e, &validation) {
				t.Fatal("unexpected concurrent operation error", e)
			}
		}
	}
	x, err = d.Item(ctx, u.ID, x.ID)
	if err != nil || x.Quantity == nil || *x.Quantity != 2 || successes != 1 {
		t.Fatal("concurrent stock invariant violated", x, successes, err)
	}
	var movements, audit int
	if err = d.SQL.QueryRowContext(ctx, "SELECT (SELECT count(*) FROM stock_operation_item r JOIN stock_operation o ON o.id=r.operation_id WHERE r.item_id=$1 AND o.direction='writeoff'),(SELECT count(*) FROM audit_log WHERE item_id=$1 AND action='operation.writeoff')", x.ID).Scan(&movements, &audit); err != nil || movements != 1 || audit != 1 {
		t.Fatal("journal and audit must match one committed operation", movements, audit, err)
	}
	hits, err := d.Search(ctx, u.ID, "гайка")
	if err != nil || len(hits) == 0 {
		t.Fatal("PostgreSQL Cyrillic search", hits, err)
	}
	if err = d.MigratePostgres(ctx); err != nil {
		t.Fatal("restart after data", err)
	}
	x, err = d.Item(ctx, u.ID, x.ID)
	if err != nil || x.Quantity == nil || *x.Quantity != 2 {
		t.Fatal("restart changed data", x, err)
	}
	checkPostgres19Backup(t, ctx, d, u.ID, x.ID)
}

func checkPostgres19Backup(t *testing.T, ctx context.Context, d *DB, userID, itemID int64) {
	t.Helper()
	objects := map[string][]byte{}
	var mu sync.Mutex
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if !strings.HasPrefix(r.Header.Get("Authorization"), "AWS4-HMAC-SHA256 Credential=key/") {
			w.WriteHeader(http.StatusForbidden)
			return
		}
		mu.Lock()
		defer mu.Unlock()
		switch r.Method {
		case http.MethodPut:
			b, err := io.ReadAll(r.Body)
			if err != nil {
				w.WriteHeader(http.StatusBadRequest)
				return
			}
			objects[r.URL.Path] = b
		case http.MethodGet:
			b, ok := objects[r.URL.Path]
			if !ok {
				w.WriteHeader(http.StatusNotFound)
				return
			}
			_, _ = w.Write(b)
		default:
			w.WriteHeader(http.StatusMethodNotAllowed)
		}
	}))
	defer srv.Close()
	newBlobs := func(bucket string) media.S3Blobs {
		client, err := s3store.New(appconfig.S3{Endpoint: srv.URL, Bucket: bucket, Region: "us-east-1", AccessKey: "key", SecretKey: "secret", PathStyle: true})
		if err != nil {
			t.Fatal(err)
		}
		return media.S3Blobs{Client: client}
	}
	source, dest := newBlobs("source-bucket"), newBlobs("dest-bucket")
	svg := []byte(`<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>`)
	im, err := media.Inspect(svg)
	if err != nil {
		t.Fatal(err)
	}
	if err = source.Put(ctx, im.Path, svg, im.MIME); err != nil {
		t.Fatal(err)
	}
	var imageID int64
	if err = d.SQL.QueryRowContext(ctx, "INSERT INTO image(path,sha256,mime) VALUES($1,$2,$3) RETURNING id", im.Path, im.Hash, im.MIME).Scan(&imageID); err != nil {
		t.Fatal(err)
	}
	exec := func(q string, args ...any) {
		t.Helper()
		if _, err := d.SQL.ExecContext(ctx, q, args...); err != nil {
			t.Fatal(err)
		}
	}
	exec("UPDATE \"user\" SET avatar_id=$1 WHERE id=$2", imageID, userID)
	cfg := appconfig.Default()
	var buf bytes.Buffer
	m, err := backup.Create(ctx, d.SQL, "postgres", source, cfg, backup.Options{IncludeImages: true, IncludeConfig: true}, &buf)
	if err != nil || len(m.Tables) != 34 || m.ImageCount != 1 {
		t.Fatal("full-schema backup with S3 originals", m, err)
	}
	a, err := backup.Open(bytes.NewReader(buf.Bytes()), int64(buf.Len()))
	if err != nil {
		t.Fatal(err)
	}
	exec("UPDATE item SET quantity=99 WHERE id=$1", itemID)
	if err = backup.Restore(ctx, d.SQL, "postgres", dest, a); err != nil {
		t.Fatal("full-schema restore", err)
	}
	var quantity int64
	if err = d.SQL.QueryRowContext(ctx, "SELECT quantity FROM item WHERE id=$1", itemID).Scan(&quantity); err != nil || quantity != 2 {
		t.Fatal("restore quantity", quantity, err)
	}
	b, err := dest.Get(ctx, im.Path)
	if err != nil || !bytes.Equal(b, svg) {
		t.Fatal("restored S3 original", err)
	}
	bad := "999999"
	for i, col := range a.Data["item"].Columns {
		if col == "store_id" {
			a.Data["item"].Rows[0][i] = &bad
		}
	}
	exec("UPDATE item SET quantity=88 WHERE id=$1", itemID)
	if err = backup.Restore(ctx, d.SQL, "postgres", dest, a); err == nil {
		t.Fatal("invalid foreign key restored")
	}
	if err = d.SQL.QueryRowContext(ctx, "SELECT quantity FROM item WHERE id=$1", itemID).Scan(&quantity); err != nil || quantity != 88 {
		t.Fatal("failed restore must roll back", quantity, err)
	}
}
