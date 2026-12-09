#!/usr/bin/env python3
"""Synthetic importer tests, never use a real server dump in CI."""
import importlib.util
import io
from pathlib import Path
import sqlite3
import unittest

spec = importlib.util.spec_from_file_location("importer", Path(__file__).with_name("import-postgres-to-sqlite.py"))
imp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(imp)

SCHEMA = """
CREATE TABLE "user"(id INTEGER PRIMARY KEY AUTOINCREMENT, email TEXT, password TEXT);
CREATE TABLE item(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT, quantity INTEGER, user_id INTEGER REFERENCES "user"(id), release_code_on_writeoff BOOLEAN);
CREATE TABLE warehouse(id INTEGER PRIMARY KEY AUTOINCREMENT);
CREATE TABLE store(id INTEGER PRIMARY KEY AUTOINCREMENT, warehouse_root_id INTEGER);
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
        self.assertEqual(self.db.execute("SELECT id,title,quantity,release_code_on_writeoff FROM item").fetchone(),
                         (20, "Гайка\tМ8\nстрока\\N", 3, 1))
        self.assertEqual(self.db.execute("SELECT password FROM user").fetchone()[0], "$2y$fixture")
        token, revoked = self.db.execute("SELECT token,revoked_at FROM user_token").fetchone()
        self.assertNotEqual(token, "original-secret")
        self.assertEqual(len(token), 128)
        self.assertIsNotNone(revoked)
        self.assertEqual(self.db.execute("SELECT * FROM font").fetchall(), [(8, "source-font")])
        self.assertEqual(self.db.execute("INSERT INTO item(title) VALUES('new')").lastrowid, 100)

    def test_reject_unknown_nonempty_table(self):
        with self.assertRaises(imp.ImportFailure):
            imp.import_copy(self.db, io.StringIO(COPY + "COPY public.unknown (id) FROM stdin;\n1\n\\.\n"))

    def test_reject_unknown_column(self):
        with self.assertRaises(imp.ImportFailure):
            imp.import_copy(self.db, io.StringIO(COPY.replace("search_vector", "unknown_value")))

    def test_reject_broken_fk(self):
        imp.import_copy(self.db, io.StringIO(COPY.replace("3\t9\tt", "3\t999\tt")))
        with self.assertRaises(imp.ImportFailure):
            imp.check_database(self.db)

    def test_legacy_nullable_images(self):
        extra = "COPY public.image (id, path, sha256, mime) FROM stdin;\n1\t\\N\t\\N\t\\N\n2\t\\N\t\\N\t\\N\n\\.\n"
        counts = imp.import_copy(self.db, io.StringIO(COPY + extra))
        self.assertEqual(counts["image"], 2)
        self.assertEqual(self.db.execute("SELECT id,path,sha256,mime FROM image ORDER BY id").fetchall(),
                         [(1, None, None, None), (2, None, None, None)])

    def test_safe_constraint_diagnostic(self):
        self.db.execute("CREATE TABLE example(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL)")
        extra = "COPY public.example (id, title) FROM stdin;\n1\t\\N\n\\.\n"
        with self.assertRaisesRegex(imp.ImportFailure, r"example, row 1: .*NOTNULL.*example\.title"):
            imp.import_copy(self.db, io.StringIO(COPY + extra))

    def test_escape(self):
        self.assertEqual(imp.decode_field(r"\303\251"), "é")
        self.assertIsNone(imp.decode_field(r"\N"))
        self.assertEqual(imp.decode_field(r"\\N"), r"\N")
        self.assertEqual(imp.decode_field(r"\x41"), "A")


if __name__ == "__main__":
    unittest.main()
