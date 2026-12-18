CREATE TABLE IF NOT EXISTS label_preset_style (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label_preset_id INTEGER NOT NULL REFERENCES label_preset(id) ON DELETE CASCADE,
    user_id INTEGER REFERENCES "user"(id) ON DELETE CASCADE,
    settings TEXT NOT NULL CHECK(json_valid(settings) AND json_type(settings)='object')
);
CREATE UNIQUE INDEX IF NOT EXISTS label_preset_style_global ON label_preset_style(label_preset_id) WHERE user_id IS NULL;
CREATE UNIQUE INDEX IF NOT EXISTS label_preset_style_personal ON label_preset_style(label_preset_id,user_id) WHERE user_id IS NOT NULL;
