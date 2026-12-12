-- Store image upload authorization independent of the application language.
CREATE TABLE IF NOT EXISTS image_upload(user_id INTEGER NOT NULL REFERENCES "user"(id) ON DELETE CASCADE,image_id INTEGER NOT NULL REFERENCES image(id) ON DELETE CASCADE,PRIMARY KEY(user_id,image_id));
