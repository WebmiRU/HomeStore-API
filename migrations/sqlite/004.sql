-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
CREATE TABLE property_group(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE UNIQUE INDEX property_group_user_id_title_unique ON property_group(user_id,title) WHERE deleted_at IS NULL;
ALTER TABLE property ADD COLUMN group_id INTEGER REFERENCES property_group(id) ON DELETE SET NULL ON UPDATE CASCADE;
ALTER TABLE audit_log ADD COLUMN property_group_id INTEGER REFERENCES property_group(id) ON DELETE SET NULL;
