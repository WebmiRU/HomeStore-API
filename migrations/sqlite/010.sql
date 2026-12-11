-- Ported from legacy/go/internal/store/sqlstore/migrate.go; preserve schema compatibility.
CREATE TABLE code(id INTEGER PRIMARY KEY AUTOINCREMENT,code TEXT NOT NULL,item_id INTEGER REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,store_id INTEGER REFERENCES store(id) ON DELETE CASCADE ON UPDATE CASCADE,user_id INTEGER REFERENCES "user"(id) ON DELETE SET NULL ON UPDATE CASCADE,label_list_id INTEGER,sort INTEGER NOT NULL DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,CHECK(store_id IS NULL OR item_id IS NULL));
CREATE INDEX code_code_index ON code(code);
CREATE INDEX code_item_sort_index ON code(item_id,sort);
CREATE INDEX code_store_sort_index ON code(store_id,sort);
CREATE UNIQUE INDEX code_label_list_code_unique ON code(code) WHERE label_list_id IS NOT NULL;
CREATE TABLE image_m2m_store(id INTEGER PRIMARY KEY AUTOINCREMENT,image_id INTEGER REFERENCES image(id) ON DELETE CASCADE ON UPDATE CASCADE,store_id INTEGER REFERENCES store(id) ON DELETE CASCADE ON UPDATE CASCADE,alt TEXT,weight INTEGER DEFAULT 0,created_at TIMESTAMP,updated_at TIMESTAMP,UNIQUE(image_id,store_id));
ALTER TABLE audit_log ADD COLUMN store_id INTEGER REFERENCES store(id) ON DELETE SET NULL;
