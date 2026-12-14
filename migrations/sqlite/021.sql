CREATE TABLE inventory (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER REFERENCES "user"(id) ON DELETE SET NULL,
    session_key TEXT NOT NULL UNIQUE,
    root_id INTEGER NOT NULL,
    root_kind TEXT NOT NULL CHECK(root_kind IN ('store','warehouse')),
    title TEXT NOT NULL,
    locations TEXT NOT NULL,
    mode TEXT NOT NULL DEFAULT 'presence' CHECK(mode IN ('presence','quantity','mixed')),
    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    finished_at TIMESTAMP
);
CREATE INDEX inventory_user_idx ON inventory(user_id,id);
CREATE TABLE inventory_entry (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    inventory_id INTEGER NOT NULL REFERENCES inventory(id) ON DELETE CASCADE,
    entry_key TEXT NOT NULL,
    item_id INTEGER,
    store_id INTEGER,
    title TEXT NOT NULL,
    expected INTEGER,
    actual INTEGER NOT NULL DEFAULT 0 CHECK(actual>=0),
    method TEXT NOT NULL DEFAULT 'unchecked' CHECK(method IN ('unchecked','presence','quantity','mixed')),
    kind TEXT NOT NULL CHECK(kind IN ('expected','misplaced','unknown')),
    codes TEXT NOT NULL,
    UNIQUE(inventory_id,entry_key)
);
CREATE INDEX inventory_entry_item_idx ON inventory_entry(inventory_id,item_id);
CREATE TABLE inventory_event (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    inventory_id INTEGER NOT NULL REFERENCES inventory(id) ON DELETE CASCADE,
    request_key TEXT NOT NULL,
    payload TEXT NOT NULL,
    created_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    UNIQUE(inventory_id,request_key)
);
