CREATE TABLE IF NOT EXISTS import_pending_asset (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,
    item_id INTEGER REFERENCES item(id) ON DELETE CASCADE,
    vendor_id INTEGER REFERENCES vendor(id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK(kind IN ('image','file','vendor_logo')),
    asset TEXT NOT NULL CHECK(json_valid(asset)),
    source_key TEXT NOT NULL,
    reason TEXT NOT NULL,
    CHECK((kind='vendor_logo' AND vendor_id IS NOT NULL AND item_id IS NULL) OR
          (kind IN ('image','file') AND item_id IS NOT NULL AND vendor_id IS NULL))
);
CREATE UNIQUE INDEX IF NOT EXISTS import_pending_asset_key ON import_pending_asset(user_id,kind,COALESCE(item_id,0),COALESCE(vendor_id,0),source_key);
CREATE INDEX IF NOT EXISTS import_pending_asset_item_idx ON import_pending_asset(item_id);
CREATE INDEX IF NOT EXISTS import_pending_asset_vendor_idx ON import_pending_asset(vendor_id);
