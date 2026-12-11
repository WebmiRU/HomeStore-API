package sqlstore

import (
	"context"
	"errors"
	"os"
	"testing"
	"time"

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
}
