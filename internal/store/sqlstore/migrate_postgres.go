package sqlstore

import (
	"context"
	"database/sql"
	_ "embed"
	"errors"
	"fmt"

	"github.com/WebmiRU/HomeStore-API/go-backend/internal/store"
)

//go:embed postgres/001_initial.sql
var postgresInitialSQL string

const postgresSchemaVersion = 1

var postgresRequiredTables = []string{"access_grant", "audit_log", "category", "code", "dictionary", "dictionary_value", "font", "image", "image_m2m_category", "image_m2m_item", "image_m2m_label_preset", "image_m2m_store", "image_m2m_warehouse", "item", "item_partial_property", "item_partial_remaining", "item_property", "label_list", "label_list_m2m_item", "label_list_m2m_store", "label_preset", "option", "property", "property_group", "stock_operation", "stock_operation_item", "store", "thumbnail", "unit", "user", "user_token", "vendor", "warehouse"}

type postgresSchemaQuery interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
}

// postgresSchemaState distinguishes empty databases from existing HomeStore
// installations. Existing legacy databases are never rewritten or adopted
// into the migration ledger based only on table names.
func postgresSchemaState(ctx context.Context, q postgresSchemaQuery) (bool, error) {
	var serverVersion int
	if err := q.QueryRowContext(ctx, "SELECT current_setting('server_version_num')::integer").Scan(&serverVersion); err != nil {
		return false, err
	}
	if serverVersion < 190000 || serverVersion >= 200000 {
		return false, errors.New("HomeStore requires PostgreSQL 19.x")
	}
	var ledger, users bool
	if err := q.QueryRowContext(ctx, "SELECT to_regclass('public.homestore_go_migrations') IS NOT NULL, to_regclass('public.\"user\"') IS NOT NULL").Scan(&ledger, &users); err != nil {
		return false, err
	}
	if !users {
		var objects int
		if err := q.QueryRowContext(ctx, "SELECT count(*) FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind IN ('r','p','v','m','f','S')").Scan(&objects); err != nil {
			return false, err
		}
		if ledger || objects != 0 {
			return false, errors.New("PostgreSQL public schema is not empty and is not a complete HomeStore database")
		}
		var canCreate bool
		if err := q.QueryRowContext(ctx, "SELECT has_schema_privilege(current_user,'public','CREATE') AND has_database_privilege(current_user,current_database(),'CREATE')").Scan(&canCreate); err != nil {
			return false, err
		}
		if !canCreate {
			return false, errors.New("PostgreSQL initialization requires CREATE privileges on the database and public schema")
		}
		return true, nil
	}
	if ledger {
		var version int
		if err := q.QueryRowContext(ctx, "SELECT COALESCE(MAX(version),0) FROM public.homestore_go_migrations").Scan(&version); err != nil {
			return false, err
		}
		if version != postgresSchemaVersion {
			return false, fmt.Errorf("unsupported HomeStore PostgreSQL schema version %d", version)
		}
	}
	for _, name := range postgresRequiredTables {
		var exists bool
		if err := q.QueryRowContext(ctx, "SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relname=$1 AND c.relkind IN ('r','p'))", name).Scan(&exists); err != nil {
			return false, err
		}
		if !exists {
			return false, fmt.Errorf("incomplete HomeStore PostgreSQL schema: missing table %s", name)
		}
	}
	return false, nil
}

// CheckPostgres validates the target without creating or changing any tables.
// Settings can select an empty database; initialization happens on restart.
func (d *DB) CheckPostgres(ctx context.Context) error {
	if d.dialect != store.Postgres {
		return errors.New("PostgreSQL database required")
	}
	_, err := postgresSchemaState(ctx, d.SQL)
	return err
}

// MigratePostgres creates the schema and system catalog atomically. The
// advisory transaction lock serializes simultaneous first starts.
func (d *DB) MigratePostgres(ctx context.Context) error {
	if d.dialect != store.Postgres {
		return errors.New("PostgreSQL database required")
	}
	tx, err := d.SQL.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	defer tx.Rollback()
	if _, err = tx.ExecContext(ctx, "SELECT pg_advisory_xact_lock(684392155, 1)"); err != nil {
		return err
	}
	empty, err := postgresSchemaState(ctx, tx)
	if err != nil {
		return err
	}
	if empty {
		if _, err = tx.ExecContext(ctx, postgresInitialSQL); err != nil {
			return fmt.Errorf("initialize PostgreSQL schema: %w", err)
		}
		if _, err = tx.ExecContext(ctx, "CREATE TABLE public.homestore_go_migrations (version integer PRIMARY KEY, applied_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP)"); err != nil {
			return err
		}
		if _, err = tx.ExecContext(ctx, "INSERT INTO public.homestore_go_migrations(version) VALUES($1)", postgresSchemaVersion); err != nil {
			return err
		}
	}
	return tx.Commit()
}

// PostgresHunspell reports whether the original server-side dictionary is
// available, rather than the built-in Russian-stemming fallback.
func (d *DB) PostgresHunspell(ctx context.Context) (bool, error) {
	var installed bool
	err := d.SQL.QueryRowContext(ctx, "SELECT EXISTS(SELECT 1 FROM pg_catalog.pg_ts_dict d JOIN pg_catalog.pg_ts_template t ON t.oid=d.dicttemplate JOIN pg_catalog.pg_namespace n ON n.oid=d.dictnamespace WHERE n.nspname='public' AND d.dictname='russian_hunspell' AND t.tmplname='ispell')").Scan(&installed)
	return installed, err
}
