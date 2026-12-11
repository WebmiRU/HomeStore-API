-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
CREATE TABLE dictionary(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE UNIQUE INDEX dictionary_user_id_title_unique ON dictionary(user_id,title) WHERE deleted_at IS NULL;
CREATE TABLE dictionary_value(id INTEGER PRIMARY KEY AUTOINCREMENT,dictionary_id INTEGER NOT NULL REFERENCES dictionary(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL CHECK(length(title)<=500),created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE UNIQUE INDEX dictionary_value_dictionary_id_title_unique ON dictionary_value(dictionary_id,title) WHERE deleted_at IS NULL;
ALTER TABLE property ADD COLUMN dictionary_id INTEGER REFERENCES dictionary(id) ON DELETE SET NULL ON UPDATE CASCADE;
ALTER TABLE audit_log ADD COLUMN dictionary_id INTEGER REFERENCES dictionary(id) ON DELETE SET NULL;
ALTER TABLE audit_log ADD COLUMN dictionary_value_id INTEGER REFERENCES dictionary_value(id) ON DELETE SET NULL;
