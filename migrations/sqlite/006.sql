-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
ALTER TABLE property ADD COLUMN title TEXT NOT NULL DEFAULT '';
ALTER TABLE property ADD COLUMN type TEXT NOT NULL DEFAULT 'string' CHECK(type IN ('string','int','float','bool','dictionary'));
ALTER TABLE property ADD COLUMN created_at TIMESTAMP;
ALTER TABLE property ADD COLUMN updated_at TIMESTAMP;
CREATE UNIQUE INDEX property_user_id_title_unique ON property(user_id,title) WHERE deleted_at IS NULL AND title<>'';
CREATE TABLE item_property(id INTEGER PRIMARY KEY AUTOINCREMENT,item_id INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,property_id INTEGER NOT NULL REFERENCES property(id) ON DELETE CASCADE ON UPDATE CASCADE,value TEXT,dictionary_value_id INTEGER REFERENCES dictionary_value(id) ON DELETE CASCADE ON UPDATE CASCADE,sort INTEGER NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP);
CREATE INDEX item_property_item_id_index ON item_property(item_id);
CREATE INDEX item_property_property_id_index ON item_property(property_id);
ALTER TABLE audit_log ADD COLUMN property_id INTEGER REFERENCES property(id) ON DELETE SET NULL;
