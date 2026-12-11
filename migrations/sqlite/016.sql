CREATE TABLE image_new(id INTEGER PRIMARY KEY AUTOINCREMENT,path TEXT,sha256 TEXT UNIQUE,mime TEXT,width INTEGER,height INTEGER,original_name TEXT,size INTEGER,created_at TIMESTAMP,updated_at TIMESTAMP);
INSERT INTO image_new(id,path,sha256,mime,width,height,original_name,size,created_at,updated_at) SELECT id,path,sha256,mime,width,height,original_name,size,created_at,updated_at FROM image;
UPDATE sqlite_sequence SET seq=MAX(seq,COALESCE((SELECT seq FROM sqlite_sequence WHERE name='image'),0)) WHERE name='image_new';
INSERT INTO sqlite_sequence(name,seq) SELECT 'image_new',seq FROM sqlite_sequence WHERE name='image' AND NOT EXISTS(SELECT 1 FROM sqlite_sequence WHERE name='image_new');
DROP TABLE image;
ALTER TABLE image_new RENAME TO image;
