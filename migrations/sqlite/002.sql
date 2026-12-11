-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
ALTER TABLE audit_log ADD COLUMN unit_id INTEGER REFERENCES unit(id) ON DELETE SET NULL;
