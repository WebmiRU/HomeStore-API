CREATE TABLE IF NOT EXISTS import_catalog_match (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('vendor','property')),
    source_key TEXT NOT NULL,
    target_id INTEGER NOT NULL CHECK(target_id>0),
    UNIQUE(user_id,kind,source_key)
);
