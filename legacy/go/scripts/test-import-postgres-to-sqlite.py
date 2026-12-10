#!/usr/bin/env python3
"""Synthetic importer tests, never use a real server dump in CI."""
import importlib.util
import io
from pathlib import Path
import sqlite3
import unittest

spec = importlib.util.spec_from_file_location(
    "importer", Path(__file__).with_name("import-postgres-to-sqlite.py")
)
imp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(imp)

SCHEMA = """
CREATE TABLE "user"(id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT, password TEXT);
CREATE TABLE item(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT, quantity INTEGER, user_id INTEGER REFERENCES "user"(id), release_code_on_writeoff BOOLEAN);
CREATE TABLE warehouse(id INTEGER PRIMARY KEY AUTOINCREMENT, deleted_at TIMESTAMP);
CREATE TABLE store(id INTEGER PRIMARY KEY AUTOINCREMENT, warehouse_root_id INTEGER, parent_id INTEGER REFERENCES store(id), warehouse_id INTEGER REFERENCES warehouse(id), deleted_at TIMESTAMP);
CREATE TABLE label_list(id INTEGER PRIMARY KEY AUTOINCREMENT);
CREATE TABLE code(id INTEGER PRIMARY KEY AUTOINCREMENT, code TEXT, item_id INTEGER REFERENCES item(id), label_list_id INTEGER);
CREATE TABLE user_token(id INTEGER PRIMARY KEY AUTOINCREMENT, user_id INTEGER REFERENCES "user"(id), token TEXT, revoked_at TIMESTAMP);
CREATE TABLE image(id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT, sha256 TEXT UNIQUE, mime TEXT);
CREATE TABLE font(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT);
INSERT INTO font VALUES(1,'seed');
"""
COPY = r"""COPY public."user" (id, email, password) FROM stdin;
9	a@example.test	$2y$fixture
\.
COPY public.item (id, title, quantity, user_id, release_code_on_writeoff, search_vector) FROM stdin;
20	Гайка\tМ8\nстрока\\N	3	9	t	ignored
\.
COPY public.store (id, warehouse_root_id) FROM stdin;
4	\N
\.
COPY public.code (id, code, item_id, label_list_id) FROM stdin;
21	00001234	20	\N
\.
COPY public.user_token (id, user_id, token, revoked_at) FROM stdin;
30	9	original-secret	\N
\.
COPY public.font (id, name) FROM stdin;
8	source-font
\.
SELECT pg_catalog.setval('public.item_id_seq', 99, true);
COPY public.sessions (id) FROM stdin;
session-secret
\.
DROP TABLE item;
"""


class ImportTest(unittest.TestCase):
    def setUp(self):
        self.db = sqlite3.connect(":memory:")
        self.db.executescript(SCHEMA)

    def tearDown(self):
        self.db.close()

    def test_import(self):
        counts = imp.import_copy(self.db, io.StringIO(COPY))
        imp.check_database(self.db)
        self.assertEqual(counts["item"], 1)
        self.assertNotIn("sessions", counts)
        self.assertEqual(
            self.db.execute(
                "SELECT id,title,quantity,release_code_on_writeoff FROM item"
            ).fetchone(),
            (20, "Гайка\tМ8\nстрока\\N", 3, 1),
        )
        self.assertEqual(self.db.execute("SELECT password FROM user").fetchone()[0], "$2y$fixture")
        token, revoked = self.db.execute("SELECT token,revoked_at FROM user_token").fetchone()
        self.assertNotEqual(token, "original-secret")
        self.assertEqual(len(token), 128)
        self.assertIsNotNone(revoked)
        self.assertEqual(self.db.execute("SELECT * FROM font").fetchall(), [(8, "source-font")])
        self.assertEqual(self.db.execute("INSERT INTO item(title) VALUES('new')").lastrowid, 100)

    def test_reject_unknown_nonempty_table(self):
        with self.assertRaises(imp.ImportFailure):
            imp.import_copy(
                self.db, io.StringIO(COPY + "COPY public.unknown (id) FROM stdin;\n1\n\\.\n")
            )

    def test_reject_unknown_column(self):
        with self.assertRaises(imp.ImportFailure):
            imp.import_copy(self.db, io.StringIO(COPY.replace("search_vector", "unknown_value")))

    def test_reject_broken_fk(self):
        imp.import_copy(self.db, io.StringIO(COPY.replace("3\t9\tt", "3\t999\tt")))
        with self.assertRaises(imp.ImportFailure):
            imp.check_database(self.db)

    def test_rebuild_warehouse_roots(self):
        imp.import_copy(self.db, io.StringIO(COPY))
        self.db.executescript(
            """
            INSERT INTO warehouse(id,deleted_at) VALUES(7,NULL),(8,'2026-01-01');
            UPDATE store SET warehouse_root_id=999 WHERE id=4;
            INSERT INTO store(id,parent_id,warehouse_id,warehouse_root_id,deleted_at)
            VALUES (10,NULL,7,999,NULL), (11,10,NULL,999,NULL),
                   (12,11,NULL,NULL,'2026-01-01'), (13,4,NULL,999,NULL),
                   (14,NULL,8,8,NULL), (15,14,NULL,999,NULL),
                   (16,NULL,7,7,NULL), (17,16,NULL,8,NULL);
        """
        )
        before = self.db.execute(
            "SELECT id,parent_id,warehouse_id,deleted_at FROM store ORDER BY id"
        ).fetchall()
        self.assertEqual(imp.rebuild_warehouse_roots(self.db), 7)
        self.assertEqual(
            self.db.execute("SELECT id,warehouse_root_id FROM store ORDER BY id").fetchall(),
            [(4, None), (10, 7), (11, 7), (12, 7), (13, None), (14, 8), (15, 8), (16, 7), (17, 7)],
        )
        self.assertEqual(
            before,
            self.db.execute(
                "SELECT id,parent_id,warehouse_id,deleted_at FROM store ORDER BY id"
            ).fetchall(),
        )
        self.assertEqual(imp.rebuild_warehouse_roots(self.db), 0)
        imp.check_database(self.db)

    def test_rebuild_rejects_cycles_without_partial_updates(self):
        imp.import_copy(self.db, io.StringIO(COPY))
        self.db.executescript(
            """
            UPDATE store SET warehouse_root_id=999 WHERE id=4;
            INSERT INTO store(id,parent_id,warehouse_root_id) VALUES(10,11,999),(11,10,999);
        """
        )
        with self.assertRaisesRegex(imp.ImportFailure, "Cycle"):
            imp.rebuild_warehouse_roots(self.db)
        self.assertEqual(
            self.db.execute("SELECT warehouse_root_id FROM store WHERE id=4").fetchone(), (999,)
        )

    def test_rebuild_rejects_conflicting_warehouses(self):
        imp.import_copy(self.db, io.StringIO(COPY))
        self.db.executescript(
            """
            INSERT INTO warehouse(id) VALUES(7),(8);
            INSERT INTO store(id,parent_id,warehouse_id) VALUES(10,NULL,7),(11,10,8);
        """
        )
        with self.assertRaisesRegex(imp.ImportFailure, "Conflicting"):
            imp.rebuild_warehouse_roots(self.db)

    def test_rebuild_rejects_missing_parent_or_warehouse(self):
        imp.import_copy(self.db, io.StringIO(COPY))
        self.db.execute("UPDATE store SET parent_id=999 WHERE id=4")
        with self.assertRaisesRegex(imp.ImportFailure, "Broken store.parent_id"):
            imp.rebuild_warehouse_roots(self.db)
        self.db.execute("UPDATE store SET parent_id=NULL,warehouse_id=999 WHERE id=4")
        with self.assertRaisesRegex(imp.ImportFailure, "Broken store.warehouse_id"):
            imp.rebuild_warehouse_roots(self.db)

    def test_legacy_nullable_images(self):
        extra = "COPY public.image (id, path, sha256, mime) FROM stdin;\n1\t\\N\t\\N\t\\N\n2\t\\N\t\\N\t\\N\n\\.\n"
        counts = imp.import_copy(self.db, io.StringIO(COPY + extra))
        self.assertEqual(counts["image"], 2)
        self.assertEqual(
            self.db.execute("SELECT id,path,sha256,mime FROM image ORDER BY id").fetchall(),
            [(1, None, None, None), (2, None, None, None)],
        )

    def test_safe_constraint_diagnostic(self):
        self.db.execute(
            "CREATE TABLE example(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL)"
        )
        extra = "COPY public.example (id, title) FROM stdin;\n1\t\\N\n\\.\n"
        with self.assertRaisesRegex(
            imp.ImportFailure, r"example, row 1: .*NOTNULL.*example\.title"
        ):
            imp.import_copy(self.db, io.StringIO(COPY + extra))

    def test_escape(self):
        self.assertEqual(imp.decode_field(r"\303\251"), "é")
        self.assertIsNone(imp.decode_field(r"\N"))
        self.assertEqual(imp.decode_field(r"\\N"), r"\N")
        self.assertEqual(imp.decode_field(r"\x41"), "A")


if __name__ == "__main__":
    unittest.main()
