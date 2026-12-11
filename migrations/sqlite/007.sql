-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
CREATE TABLE warehouse(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER REFERENCES "user"(id) ON DELETE SET NULL ON UPDATE CASCADE,title TEXT NOT NULL,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE TABLE access_grant(id INTEGER PRIMARY KEY AUTOINCREMENT,owner_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,entity_type TEXT NOT NULL DEFAULT 'warehouse',entity_id INTEGER,rights TEXT NOT NULL CHECK(json_valid(rights) AND json_type(rights)='array'),created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(owner_id,entity_type,entity_id,user_id));
CREATE INDEX access_grant_user_entity_idx ON access_grant(user_id,entity_type,entity_id,owner_id);
CREATE TABLE image_m2m_warehouse(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,warehouse_id INTEGER REFERENCES warehouse(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,warehouse_id));
ALTER TABLE audit_log ADD COLUMN warehouse_id INTEGER REFERENCES warehouse(id) ON DELETE SET NULL;
ALTER TABLE audit_log ADD COLUMN access_grant_id INTEGER REFERENCES access_grant(id) ON DELETE SET NULL;
