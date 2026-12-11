-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
CREATE TABLE category(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE ON UPDATE CASCADE,title TEXT NOT NULL,parent_id INTEGER REFERENCES category(id) ON DELETE CASCADE ON UPDATE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE UNIQUE INDEX category_user_parent_title_unique ON category(user_id,COALESCE(parent_id,0),title) WHERE deleted_at IS NULL;
CREATE INDEX category_parent_id_index ON category(parent_id);
CREATE TABLE image_m2m_category(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,category_id INTEGER REFERENCES category(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,category_id));
ALTER TABLE audit_log ADD COLUMN category_id INTEGER REFERENCES category(id) ON DELETE SET NULL;
CREATE TABLE store(id INTEGER PRIMARY KEY AUTOINCREMENT,title TEXT NOT NULL,title_print TEXT,parent_id INTEGER REFERENCES store(id) ON DELETE CASCADE ON UPDATE CASCADE,warehouse_id INTEGER REFERENCES warehouse(id) ON DELETE SET NULL,warehouse_root_id INTEGER,user_id INTEGER REFERENCES "user"(id) ON DELETE SET NULL ON UPDATE CASCADE,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE INDEX store_parent_id_index ON store(parent_id);
CREATE INDEX store_warehouse_root_id_index ON store(warehouse_root_id);
CREATE INDEX store_user_id_index ON store(user_id);
CREATE TABLE item(id INTEGER PRIMARY KEY AUTOINCREMENT,title TEXT NOT NULL,title_print TEXT,store_id INTEGER REFERENCES store(id) ON DELETE SET NULL ON UPDATE CASCADE,category_id INTEGER REFERENCES category(id) ON DELETE SET NULL ON UPDATE CASCADE,vendor_id INTEGER REFERENCES vendor(id) ON DELETE SET NULL ON UPDATE CASCADE,quantity INTEGER,user_id INTEGER REFERENCES "user"(id) ON DELETE SET NULL ON UPDATE CASCADE,release_code_on_writeoff BOOLEAN NOT NULL DEFAULT 0,partial_writeoff BOOLEAN NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,deleted_at TIMESTAMP);
CREATE INDEX item_user_id_index ON item(user_id);
CREATE INDEX item_store_id_index ON item(store_id);
CREATE INDEX item_category_id_index ON item(category_id);
