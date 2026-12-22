ALTER TABLE option ADD COLUMN show_favorites BOOLEAN NOT NULL DEFAULT 1 CHECK(show_favorites IN (0,1));
CREATE TABLE item_favorite (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE ON UPDATE CASCADE,
    item_id INTEGER NOT NULL REFERENCES item(id) ON DELETE CASCADE ON UPDATE CASCADE,
    sort_order INTEGER NOT NULL DEFAULT 0 CHECK(sort_order BETWEEN -2147483648 AND 2147483647),
    UNIQUE(user_id,item_id)
);
CREATE INDEX item_favorite_order_idx ON item_favorite(user_id,sort_order,id);
CREATE INDEX item_favorite_item_idx ON item_favorite(item_id);
