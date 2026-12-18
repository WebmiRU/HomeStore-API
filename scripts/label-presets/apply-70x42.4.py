#!/usr/bin/env python3
"""Install the editable test preset in an existing HomeStore SQLite database."""
import argparse
from datetime import datetime
import math
from pathlib import Path
import sqlite3

TITLE = "Этикетка 70х42.4мм"
SQL = Path(__file__).with_name("70x42.4.sql")


def visible(conn):
    return conn.execute(
        """SELECT id, is_system, page_width, page_height,
                  page_margin_left, page_margin_right, page_margin_top, page_margin_bottom,
                  cell_width, cell_height
           FROM label_preset WHERE title = ? AND deleted_at IS NULL
             AND (user_id = 1 OR is_system) ORDER BY is_system DESC, id""",
        (TITLE,),
    ).fetchall()


def report(row):
    i, system, pw, ph, ml, mr, mt, mb, cw, ch = row
    if cw > 0 and ch > 0:
        cols = math.floor((pw - ml - mr) / cw + 1e-9)
        rows = math.floor((ph - mt - mb) / ch + 1e-9)
        print(f"ID {i}: {cols} x {rows}, {cols * rows} labels per sheet; system={bool(system)}")
    else:
        print(f"ID {i}: invalid preset dimensions; edit in HomeStore.")


def apply(db: Path):
    # mode=rw is deliberate: a typo must not create a new database.
    conn = sqlite3.connect(db.resolve(strict=True).as_uri() + "?mode=rw", uri=True, timeout=5)
    try:
        conn.execute("PRAGMA foreign_keys=ON")
        if not conn.execute('SELECT 1 FROM "user" WHERE id=1 AND deleted_at IS NULL').fetchone():
            raise ValueError("Active user ID 1 not found. Use the SQL script with the correct owner ID.")
        old = visible(conn)
        if old:
            print("Preset already exists. Nothing changed.")
            for row in old:
                report(row)
            return
        if not conn.execute("SELECT 1 FROM font WHERE key='robotocondensedb'").fetchone():
            raise ValueError("HomeStore font robotocondensedb not found. Nothing changed.")
        if conn.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
            raise ValueError("Database quick_check failed. Nothing changed.")

        stamp = datetime.now().strftime("%Y%m%d-%H%M%S-%f")
        backup = db.with_name(f"{db.name}.before-label70-{stamp}.sqlite")
        # A SQLite online backup includes committed WAL data, unlike a raw file copy.
        with backup.open("xb"):
            pass
        try:
            dest = sqlite3.connect(backup)
            try:
                conn.backup(dest)
                if dest.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
                    raise ValueError("Backup quick_check failed")
            finally:
                dest.close()
        except BaseException:
            backup.unlink(missing_ok=True)
            raise
        print(f"Backup: {backup}")

        conn.executescript(SQL.read_text(encoding="utf-8"))
        new = visible(conn)
        if len(new) != 1 or new[0][1] or new[0][8:] != (70.0, 42.4):
            raise ValueError("Unexpected result. Inspect the preset and the backup before proceeding.")
        print("Created:", TITLE)
        report(new[0])
    finally:
        conn.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("database", type=Path, help="Path to the existing SQLite database")
    args = parser.parse_args()
    try:
        apply(args.database)
    except (OSError, sqlite3.Error, ValueError) as err:
        parser.exit(1, f"Error: {err}\n")


if __name__ == "__main__":
    main()
