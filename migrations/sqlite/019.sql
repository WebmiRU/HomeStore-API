ALTER TABLE access_grant ADD COLUMN parent_grant_id INTEGER REFERENCES access_grant(id) ON DELETE CASCADE DEFERRABLE INITIALLY DEFERRED;
CREATE INDEX access_grant_parent_idx ON access_grant(parent_grant_id);
