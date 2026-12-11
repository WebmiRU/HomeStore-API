-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
CREATE TABLE vendor(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),description TEXT,logo_id INTEGER REFERENCES image(id) ON DELETE SET NULL ON UPDATE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE UNIQUE INDEX vendor_user_id_title_unique ON vendor(user_id,title) WHERE deleted_at IS NULL;
ALTER TABLE audit_log ADD COLUMN vendor_id INTEGER REFERENCES vendor(id) ON DELETE SET NULL;
