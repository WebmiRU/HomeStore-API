#!/usr/bin/env python3
"""Exercise the manual script against the real SQLite migration's table definitions."""
from pathlib import Path
from contextlib import closing
import os
import math
import sqlite3
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
SCHEMA = (HERE.parents[1] / "migrations/sqlite/013.sql").read_text(encoding="utf-8")
TOOL = HERE / "apply-70x42.4.py"


class PresetTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.db = Path(self.temp.name) / "database.sqlite"
        with closing(sqlite3.connect(self.db)) as c, c:
            c.executescript('CREATE TABLE "user"(id INTEGER PRIMARY KEY, deleted_at TIMESTAMP); INSERT INTO "user" VALUES(1,NULL),(2,NULL);')
            c.executescript("\n".join(line for line in SCHEMA.splitlines() if line.startswith((
                "CREATE TABLE font(", "CREATE TABLE label_preset(", "CREATE UNIQUE INDEX label_preset_"))))
            c.execute("INSERT INTO font(name,key) VALUES('Roboto Condensed Bold','robotocondensedb')")

    def run_tool(self, path=None):
        return subprocess.run([sys.executable, str(TOOL), str(path or self.db)],
                              capture_output=True, text=True, encoding="utf-8",
                              env={**os.environ, "PYTHONIOENCODING": "utf-8"})

    def test_create_backup_and_keep_edits(self):
        result = self.run_tool()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("3 x 7, 21", result.stdout)
        with closing(sqlite3.connect(self.db)) as c, c:
            r = c.execute("SELECT user_id,is_system,page_width,page_height,page_margin_left,page_margin_right,page_margin_top,page_margin_bottom,cell_width,cell_height,barcode_size FROM label_preset").fetchone()
            self.assertEqual(r[:2], (1, 0))
            _, _, pw, ph, ml, mr, mt, mb, cw, ch, size = r
            self.assertEqual((cw, ch, size), (70.0, 42.4, 18.0))
            self.assertEqual((math.floor((pw-ml-mr)/cw+1e-9), math.floor((ph-mt-mb)/ch+1e-9)), (3,7))
            c.execute("UPDATE label_preset SET barcode_size=19")
        backups = list(self.db.parent.glob("*.before-label70-*.sqlite"))
        self.assertEqual(len(backups), 1)
        with closing(sqlite3.connect(backups[0])) as c, c:
            self.assertEqual(c.execute("SELECT count(*) FROM label_preset").fetchone()[0], 0)
        self.assertEqual(self.run_tool().returncode, 0)
        with closing(sqlite3.connect(self.db)) as c, c:
            self.assertEqual(c.execute("SELECT count(*),max(barcode_size) FROM label_preset").fetchone(), (1,19))
        self.assertEqual(len(list(self.db.parent.glob("*.before-label70-*.sqlite"))), 1)

    def test_refuse_missing_owner(self):
        with closing(sqlite3.connect(self.db)) as c, c:
            c.execute('UPDATE "user" SET deleted_at=CURRENT_TIMESTAMP WHERE id=1')
        self.assertNotEqual(self.run_tool().returncode, 0)
        with closing(sqlite3.connect(self.db)) as c, c:
            self.assertEqual(c.execute("SELECT count(*) FROM label_preset").fetchone()[0], 0)

    def test_refuse_nonexistent_database(self):
        p = self.db.with_name("missing.sqlite")
        self.assertNotEqual(self.run_tool(p).returncode, 0)
        self.assertFalse(p.exists())


if __name__ == "__main__":
    unittest.main()
