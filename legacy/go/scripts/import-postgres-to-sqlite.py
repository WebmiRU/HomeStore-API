#!/usr/bin/env python3
"""Create a local HomeStore SQLite test copy from a PostgreSQL archive.

No PostgreSQL server required. pg_restore decodes the archive to COPY data;
this program never executes SQL supplied by the dump.
"""
import argparse
import json
import math
import os
from pathlib import Path
import re
import secrets
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_DUMP = ROOT / "reference/migration/homestore_20261209_002536.dump"
DEFAULT_OUTPUT = ROOT / "data/test.sqlite"
FRAMEWORK = {
    "migrations",
    "users",
    "password_reset_tokens",
    "sessions",
    "cache",
    "cache_locks",
    "jobs",
    "job_batches",
    "failed_jobs",
}
GENERATED = {
    "item": {"search_vector", "morph_vector"},
    "store": {"search_vector", "morph_vector"},
    "label_list": {"search_vector", "morph_vector"},
    "item_property": {"value_text", "value_int", "value_float", "value_bool"},
}
IDENT = r'(?:"[A-Za-z_][A-Za-z_0-9]*"|[A-Za-z_][A-Za-z_0-9]*)'
COPY = re.compile(r"^COPY (?:public\.)?(" + IDENT + r") \(([^)]+)\) FROM stdin;$")
SEQUENCE = re.compile(
    r"^SELECT pg_catalog\.setval\('(?:public\.)?\"?([A-Za-z_][A-Za-z_0-9]*)\"?', ([0-9]+), (true|false)\);$"
)
ESCAPE = re.compile(rb"\\(?:[0-7]{1,3}|x[0-9A-Fa-f]{1,2}|.)", re.DOTALL)
ESCAPES = {
    b"b": b"\b",
    b"f": b"\f",
    b"n": b"\n",
    b"r": b"\r",
    b"t": b"\t",
    b"v": b"\v",
    b"\\": b"\\",
}


class ImportFailure(Exception):
    pass


def ident(s):
    if not re.fullmatch(IDENT, s):
        raise ImportFailure("Unsupported identifier")
    return s.strip('"')


def quoted(s):
    return '"' + ident(s) + '"'


def decode_field(s):
    if s == r"\N":
        return None

    def replace(m):
        v = m.group()[1:]
        if v[:1] in (b"0", b"1", b"2", b"3", b"4", b"5", b"6", b"7"):
            return bytes([int(v, 8) % 256])
        if v.startswith(b"x") and len(v) > 1:
            return bytes([int(v[1:], 16)])
        return ESCAPES.get(v, v)

    return ESCAPE.sub(replace, s.encode("utf-8")).decode("utf-8")


def convert(value, kind):
    if value is None:
        return None
    kind = kind.upper()
    if kind == "BOOLEAN":
        if value in ("t", "true", "1"):
            return 1
        if value in ("f", "false", "0"):
            return 0
        raise ValueError("invalid boolean")
    if kind == "INTEGER":
        return int(value)
    if kind == "REAL":
        result = float(value)
        if not math.isfinite(result):
            raise ValueError("nonfinite numeric value")
        return result
    return value


def table_columns(db):
    result = {}
    for (name,) in db.execute(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'"
    ):
        result[name] = {r[1]: r[2] for r in db.execute("PRAGMA table_info(" + quoted(name) + ")")}
    return result


def import_copy(db, stream):
    """Import data in one transaction; errors report table/row, never values."""
    columns = table_columns(db)
    counts, sequences, seen, skipped = {}, {}, set(), {}
    revoked = datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S")
    current = None
    for raw in stream:
        line = raw.rstrip("\n")
        if line.endswith("\r"):
            line = line[:-1]
        if current is None:
            match = COPY.fullmatch(line)
            if not match:
                if line.startswith("COPY "):
                    raise ImportFailure("Unsupported COPY header")
                seq = SEQUENCE.fullmatch(line)
                if seq:
                    sequences[seq[1]] = max(0, int(seq[2]) - (seq[3] == "false"))
                # SET, comments and other statements are intentionally never executed.
                if line.startswith("INSERT INTO "):
                    raise ImportFailure("Expected COPY format, not INSERT statements")
                continue
            table = ident(match[1])
            source = [ident(c.strip()) for c in match[2].split(",")]
            if len(set(source)) != len(source) or table in seen:
                raise ImportFailure("Duplicate COPY table or column: " + table)
            seen.add(table)
            if table == "homestore_go_migrations":
                raise ImportFailure("Source must be a PostgreSQL application dump")
            if table == "file" and table not in columns:
                # The old placeholder file table has no Go API. Preserve its
                # metadata rather than dropping any potentially useful records.
                db.execute(
                    "CREATE TABLE file(id INTEGER PRIMARY KEY AUTOINCREMENT, created_at TIMESTAMP, updated_at TIMESTAMP)"
                )
                columns = table_columns(db)
            skip = table in FRAMEWORK or table not in columns
            if skip:
                indexes, target, stmt = [], [], None
                if table not in FRAMEWORK:
                    skipped[table] = 0
            else:
                unknown = set(source) - set(columns[table]) - GENERATED.get(table, set())
                if unknown:
                    raise ImportFailure(
                        "Unmapped columns in " + table + ": " + ", ".join(sorted(unknown))
                    )
                indexes = [i for i, c in enumerate(source) if c in columns[table]]
                target = [source[i] for i in indexes]
                if not target:
                    raise ImportFailure("No mapped columns in " + table)
                if "id" in columns[table] and "id" not in target:
                    raise ImportFailure("Missing IDs in " + table)
                # The Go initializer seeds fonts, presets and thumbnails. Replace
                # their defaults with the source IDs and rows, not merged IDs.
                db.execute("DELETE FROM " + quoted(table))
                stmt = (
                    "INSERT INTO "
                    + quoted(table)
                    + "("
                    + ",".join(map(quoted, target))
                    + ") VALUES ("
                    + ",".join("?" for _ in target)
                    + ")"
                )
            current = (table, source, indexes, target, stmt)
            counts[table] = 0
            continue
        table, source, indexes, target, stmt = current
        if line == r"\.":
            current = None
            continue
        counts[table] += 1
        n = counts[table]
        if stmt is None:
            if table not in FRAMEWORK:
                skipped[table] += 1
            continue
        parts = line.split("\t")
        if len(parts) != len(source):
            raise ImportFailure(f"{table}, row {n}: unexpected COPY field count")
        try:
            values = []
            for i, c in zip(indexes, target):
                try:
                    values.append(convert(decode_field(parts[i]), columns[table][c]))
                except (ValueError, OverflowError, UnicodeError):
                    raise ImportFailure(
                        f"{table}, row {n}, column {c}: invalid {columns[table][c]} value"
                    ) from None
            if table == "user_token":
                # Preserve token IDs/history but never reuse live bearer secrets.
                if "token" not in target or "revoked_at" not in target:
                    raise ValueError("required token security columns missing")
                values[target.index("token")] = secrets.token_hex(64)
                idx = target.index("revoked_at")
                if values[idx] is None:
                    values[idx] = revoked
            db.execute(stmt, values)
        except sqlite3.Error as exc:
            # Never include raw values or SQL. Only report the error class and
            # validated column names for standard SQLite constraint messages.
            code = getattr(exc, "sqlite_errorname", type(exc).__name__)
            detail = ""
            for prefix in ("NOT NULL constraint failed: ", "UNIQUE constraint failed: "):
                if str(exc).startswith(prefix):
                    fields = str(exc)[len(prefix) :].split(", ")
                    valid = {f"{table}.{c}" for c in columns[table]}
                    if fields and all(field in valid for field in fields):
                        detail = " (" + ", ".join(fields) + ")"
                    break
            raise ImportFailure(f"{table}, row {n}: {code}{detail}") from None
        except (ValueError, OverflowError, UnicodeError):
            raise ImportFailure(f"{table}, row {n}: value or schema constraint mismatch") from None
    if current is not None:
        raise ImportFailure("Truncated COPY block")
    nonempty = [name for name, count in skipped.items() if count]
    if nonempty:
        raise ImportFailure("Unmapped nonempty tables: " + ", ".join(sorted(nonempty)))
    for table in ("user", "item", "store", "code"):
        if table not in seen:
            raise ImportFailure("Expected application table missing: " + table)
    if counts["user"] < 1:
        raise ImportFailure("Source contains no users")
    for table, count in counts.items():
        if table in columns and table not in FRAMEWORK:
            actual = db.execute("SELECT count(*) FROM " + quoted(table)).fetchone()[0]
            if actual != count:
                raise ImportFailure("Row count mismatch: " + table)
    # Preserve the sequence high-water mark too, so newly created objects
    # cannot reuse IDs of historically deleted objects.
    for table in columns:
        if table not in seen or "id" not in columns[table]:
            continue
        maximum = db.execute("SELECT COALESCE(max(id),0) FROM " + quoted(table)).fetchone()[0]
        seq = max(maximum, sequences.get(table + "_id_seq", 0))
        result = db.execute("UPDATE sqlite_sequence SET seq=? WHERE name=?", (seq, table))
        if not result.rowcount:
            db.execute("INSERT INTO sqlite_sequence(name,seq) VALUES (?,?)", (table, seq))
    return {t: n for t, n in counts.items() if t not in FRAMEWORK and t in columns}


def rebuild_warehouse_roots(db):
    """Rebuild the derived warehouse ID, not the actual placement relations.

    The Laravel schema has a nullable, indexed warehouse_root_id but no FK.
    Physical warehouse deletion can leave that cache pointing at a removed
    warehouse. Include soft-deleted stores/warehouses: their links are real
    and must remain usable for historical records and restore.
    """
    warehouses = {row[0] for row in db.execute("SELECT id FROM warehouse")}
    stores = {
        row[0]: row[1:]
        for row in db.execute("SELECT id, parent_id, warehouse_id, warehouse_root_id FROM store")
    }
    roots = {}
    for start in stores:
        trail, visiting = [], set()
        current = start
        while current is not None and current not in roots:
            if current in visiting:
                raise ImportFailure("Cycle in store.parent_id; cannot rebuild warehouse roots")
            if current not in stores:
                raise ImportFailure("Broken store.parent_id; cannot rebuild warehouse roots")
            visiting.add(current)
            trail.append(current)
            current = stores[current][0]
        inherited = roots[current] if current is not None else None
        for store_id in reversed(trail):
            parent, direct, previous = stores[store_id]
            if direct is not None and direct not in warehouses:
                raise ImportFailure("Broken store.warehouse_id; cannot rebuild warehouse roots")
            if direct is not None and inherited is not None and direct != inherited:
                raise ImportFailure(
                    "Conflicting direct and inherited warehouse IDs; cannot safely rebuild warehouse roots"
                )
            inherited = direct if direct is not None else inherited
            roots[store_id] = inherited

    # Resolve the entire graph before applying anything. Preserve all IDs,
    # physical relations, timestamps, stock and historical audit records.
    changes = [(root, store_id) for store_id, root in roots.items() if stores[store_id][2] != root]
    db.executemany("UPDATE store SET warehouse_root_id=? WHERE id=?", changes)
    return len(changes)


def check_database(db):
    violations = db.execute("PRAGMA foreign_key_check").fetchall()
    if violations:
        tables = sorted({str(r[0]) for r in violations})
        raise ImportFailure(f"{len(violations)} broken foreign keys: " + ", ".join(tables))
    # These are denormalized/legacy links without a SQLite FK constraint.
    for table, col, target in (
        ("code", "label_list_id", "label_list"),
        ("store", "warehouse_root_id", "warehouse"),
    ):
        n = db.execute(
            f"SELECT count(*) FROM {table} x WHERE x.{col} IS NOT NULL AND "
            f"NOT EXISTS(SELECT 1 FROM {target} y WHERE y.id=x.{col})"
        ).fetchone()[0]
        if n:
            raise ImportFailure(f"{n} broken references in {table}.{col}")
    if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
        raise ImportFailure("SQLite integrity check failed")


def extract(dump, output, restore):
    executable = restore or shutil.which("pg_restore")
    if not executable and os.name == "nt":
        candidates = sorted(
            Path(os.environ.get("ProgramFiles", r"C:\Program Files")).glob(
                "PostgreSQL/*/bin/pg_restore.exe"
            ),
            key=lambda p: int(p.parents[1].name) if p.parents[1].name.isdigit() else 0,
            reverse=True,
        )
        executable = str(candidates[0]) if candidates else None
    args = ["--data-only", "--no-owner", "--no-privileges", "--file=-"]
    if executable:
        cmd = [str(executable), *args, str(dump)]
    elif shutil.which("docker"):
        # No DB server and no exposed ports: only a temporary pg_restore process.
        cmd = [
            "docker",
            "run",
            "--rm",
            "--network",
            "none",
            "--mount",
            f"type=bind,source={dump},target=/input.dump,readonly",
            "postgres:18",
            "pg_restore",
            *args,
            "/input.dump",
        ]
    else:
        raise ImportFailure(
            "pg_restore not found. Install PostgreSQL client tools or start Docker Desktop."
        )
    print("Extracting COPY data (no PostgreSQL server needed)...", flush=True)
    with output.open("wb") as dst:
        result = subprocess.run(cmd, stdout=dst, stderr=subprocess.PIPE)
    if result.returncode:
        # Never echo pg_restore stderr: some archives contain private SQL/data.
        raise ImportFailure(
            "pg_restore failed. Check dump format, client version and Docker availability."
        )


def initialize(path, binary):
    if binary:
        cmd = [str(binary.resolve())]
    else:
        target_os = (
            "windows" if os.name == "nt" else "darwin" if sys.platform == "darwin" else "linux"
        )
        binary_name = "HomeStore.exe" if os.name == "nt" else "homestore"
        default = ROOT / "build" / target_os / binary_name
        if shutil.which("go"):
            cmd = ["go", "run", "-tags=nodynamic", "./cmd/homestore"]
        elif default.is_file():
            cmd = [str(default)]
        else:
            raise ImportFailure("Build HomeStore first or supply --binary PATH")
    config = path.parent / "import-config.json"
    config.write_text(
        json.dumps(
            {"database": {"driver": "sqlite", "sqlite_path": str(path)}, "console_colors": False}
        ),
        encoding="utf-8",
    )
    print("Initializing Go SQLite schema...", flush=True)
    subprocess.run(
        [*cmd, "-config", str(config), "-init-sqlite"],
        cwd=ROOT,
        env=dict(os.environ, CGO_ENABLED="0"),
        check=True,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dump", type=Path, default=DEFAULT_DUMP)
    parser.add_argument("--output", type=Path, default=DEFAULT_OUTPUT)
    parser.add_argument(
        "--binary",
        type=Path,
        help="HomeStore binary; otherwise use the platform build directory or go run",
    )
    parser.add_argument("--pg-restore", help="Path to compatible pg_restore")
    parser.add_argument(
        "--copy-sql", type=Path, help="Already extracted COPY-format data; mainly for tests"
    )
    args = parser.parse_args()
    output = args.output.resolve()
    dump = args.dump.resolve()
    if output.exists():
        raise ImportFailure(
            "Output already exists; choose a NEW --output path (will not overwrite)"
        )
    if args.copy_sql is None and not dump.is_file():
        raise ImportFailure("Dump not found: " + str(dump))
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".homestore-import-", dir=output.parent) as tmp:
        tmp = Path(tmp)
        sql = tmp / "data.sql"
        if args.copy_sql:
            sql = args.copy_sql.resolve()
        else:
            extract(dump, sql, args.pg_restore)
        database = tmp / "test.sqlite"
        initialize(database, args.binary)
        db = sqlite3.connect(database)
        try:
            db.execute("PRAGMA foreign_keys=OFF")
            db.execute("BEGIN IMMEDIATE")
            with sql.open("r", encoding="utf-8", newline="") as stream:
                counts = import_copy(db, stream)
            # Validate real relationships first: this repair must never mask
            # broken foreign keys. The full check runs after rebuilding.
            violations = db.execute("PRAGMA foreign_key_check").fetchall()
            if violations:
                tables = sorted({str(r[0]) for r in violations})
                raise ImportFailure(f"{len(violations)} broken foreign keys: " + ", ".join(tables))
            repaired_roots = rebuild_warehouse_roots(db)
            check_database(db)
            db.commit()
            db.execute("PRAGMA foreign_keys=ON")
            db.execute("PRAGMA wal_checkpoint(TRUNCATE)")
            db.execute("PRAGMA journal_mode=DELETE")
        except Exception:
            db.rollback()
            raise
        finally:
            db.close()
        # Hard-link publishes the completed file without an overwrite race.
        # Both locations are on the same filesystem; NTFS and ext4 support this.
        os.chmod(database, 0o600)
        os.link(database, output)
    for table, count in sorted(counts.items()):
        print(f"{table}: {count}")
    print(f"Rebuilt warehouse_root_id: {repaired_roots} rows updated.")
    print("Integrity and foreign key checks passed.")
    print("Old sessions revoked; password hashes and IDs preserved.")
    print("Image metadata imported; original image files must be copied separately.")
    print("SQLite test database:", output)


if __name__ == "__main__":
    try:
        main()
    except (ImportFailure, OSError, subprocess.SubprocessError, sqlite3.Error) as exc:
        # ImportFailure messages are deliberately data-free. Other errors may
        # contain SQL/values; report only their type.
        print(
            "Import failed:",
            str(exc) if isinstance(exc, ImportFailure) else type(exc).__name__,
            file=sys.stderr,
        )
        sys.exit(1)
