-- Dedicated empty fixture database ONLY. Minimal schema for the first
-- vertical slice, not the complete application database or a migration.
BEGIN;
CREATE TABLE "user" (
    id bigint PRIMARY KEY, name text NOT NULL, email text NOT NULL,
    deleted_at timestamp, created_at timestamp, updated_at timestamp
);
CREATE TABLE user_token (
    id bigint PRIMARY KEY, user_id bigint NOT NULL REFERENCES "user"(id),
    token text NOT NULL UNIQUE, expires_at timestamp, revoked_at timestamp,
    last_used_at timestamp, last_used_ip inet, user_agent varchar(512),
    created_at timestamp, updated_at timestamp
);
CREATE TABLE unit (
    id bigint PRIMARY KEY, user_id bigint NOT NULL REFERENCES "user"(id),
    title_short text NOT NULL, title_full text NOT NULL,
    created_at timestamp, updated_at timestamp, deleted_at timestamp
);
CREATE TABLE property (
    id bigint PRIMARY KEY, user_id bigint NOT NULL REFERENCES "user"(id),
    unit_id bigint REFERENCES unit(id), deleted_at timestamp
);
INSERT INTO "user" (id,name,email) VALUES (1,'Fixture A','a@example.test'),(2,'Fixture B','b@example.test');
INSERT INTO user_token (id,user_id,token) VALUES
    (1,1,'parity-owner-a'),(2,2,'parity-owner-b');
INSERT INTO unit (id,user_id,title_short,title_full,created_at,updated_at,deleted_at) VALUES
    (1,1,'кг','килограмм','2026-01-01 12:00:00','2026-01-02 12:00:00',NULL),
    (2,2,'м','метр','2026-01-01 12:00:00','2026-01-02 12:00:00',NULL),
    (3,1,'шт','штука',NULL,NULL,'2026-01-03 12:00:00'),
    (4,1,'л','литр',NULL,NULL,NULL);
INSERT INTO property (id,user_id,unit_id,deleted_at) VALUES
    (1,1,1,NULL),(2,2,1,NULL),(3,1,1,'2026-01-03 12:00:00');
COMMIT;
