ALTER TABLE inventory ADD COLUMN deleted_at TIMESTAMP;
CREATE INDEX inventory_trash_idx ON inventory(user_id,deleted_at);
