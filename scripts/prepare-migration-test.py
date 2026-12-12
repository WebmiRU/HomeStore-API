#!/usr/bin/env python3
"""Prepare a loopback-only Rust migration rehearsal from a stopped Go SQLite installation.

This never upgrades the original database, copies external service credentials,
or overwrites an existing destination. The clone contains private inventory data.
"""
import argparse
from contextlib import closing
import json
from pathlib import Path
import shutil
import sqlite3
import sys


def resolved(base, value):
    path = Path(value)
    return (base / path).resolve()


def copy_directory(source, destination):
    if not source.is_dir() or source.is_symlink():
        raise ValueError(f"Invalid source directory: {source}")
    for path in source.rglob("*"):
        if path.is_symlink():
            raise ValueError(f"Symlinks not supported in rehearsal: {path}")
    shutil.copytree(source, destination)


def prepare(config_path, binary, output, port=18082, owner=None):
    config_path = config_path.resolve(strict=True)
    binary = binary.resolve(strict=True)
    output = output.resolve()
    config = json.loads(config_path.read_text(encoding="utf-8-sig"))
    database = config.get("database", {})
    images = config.get("images", {})
    if database.get("driver", "sqlite") != "sqlite":
        raise ValueError("Only SQLite source installations are supported")
    if images.get("type", "local") != "local":
        raise ValueError("S3 images require an independently isolated backup/restore rehearsal")
    if not 1 <= port <= 65535:
        raise ValueError("Invalid rehearsal port")
    source = config_path.parent
    db_path = resolved(source, database.get("sqlite_path", "data/database.sqlite"))
    image_path = resolved(source, images.get("path", "data/files"))
    if not db_path.is_file():
        raise ValueError("Source database missing")
    if config_path.is_relative_to(image_path) or db_path.is_relative_to(image_path):
        raise ValueError("Image root overlaps source configuration or database")
    if output == source or output.is_relative_to(source) or output.is_relative_to(image_path) or source.is_relative_to(output):
        raise ValueError("Choose a separate new directory outside the source installation")
    if not binary.is_file() or not (binary.parent / "data/frontend/index.html").is_file() or not (binary.parent / "data/fonts/robotocondensedb.z").is_file():
        raise ValueError("Use a complete Rust portable build")
    # Require explicit owner for an old configuration without a stored ID.
    admin = owner if owner is not None else config.get("admin_user_id")
    if not isinstance(admin, int) or isinstance(admin, bool) or admin <= 0:
        raise ValueError("Specify the existing administrator ID with --owner")
    single = config.get("single_user_mode", True)
    if not isinstance(single, bool):
        raise ValueError("Invalid source user mode")

    # Exclusive directory creation ensures rollback can remove only our clone.
    output.mkdir(parents=False, exist_ok=False)
    try:
        data = output / "data"
        data.mkdir()
        with closing(sqlite3.connect(db_path.as_uri() + "?mode=ro", uri=True, timeout=5)) as old:
            if old.execute("SELECT 1 FROM \"user\" WHERE id=? AND deleted_at IS NULL", (admin,)).fetchone() is None:
                raise ValueError("Administrator does not exist in source database")
            with closing(sqlite3.connect(data / "database.sqlite")) as clone:
                old.backup(clone, pages=256)
                if clone.execute("PRAGMA quick_check").fetchall() != [("ok",)]:
                    raise ValueError("Source database failed quick_check")
                if clone.execute("PRAGMA foreign_key_check").fetchone() is not None:
                    raise ValueError("Source database has broken foreign keys; resolve them before migration")
                counts = {}
                for table in ("user", "warehouse", "store", "category", "item", "code", "image", "stock_operation", "stock_operation_item"):
                    counts[table] = clone.execute(f'SELECT count(*) FROM "{table}"').fetchone()[0]
        if image_path.exists():
            copy_directory(image_path, data / "files")
        else:
            if counts["image"]:
                raise ValueError("Image records exist but original image directory is missing")
            (data / "files").mkdir()
        for directory in ("frontend", "fonts"):
            copy_directory(binary.parent / "data" / directory, data / directory)
        # Standard locale resources, not settings or custom runtime files from the build.
        copy_directory(data / "frontend/locales", data / "locales")
        shutil.copy2(binary, output / binary.name)
        safe_config = {
            "version": 1, "single_user_mode": single, "admin_user_id": admin,
            "listen": f"127.0.0.1:{port}", "lan_ip": None,
            "database": {"driver": "sqlite", "sqlite_path": "data/database.sqlite"},
            "images": {"type": "local", "path": "data/files", "s3_id": ""},
            "backup": {"type": "local", "path": "data/backups", "s3_id": "",
                       "include_images": True, "include_config": True,
                       "include_db_credentials": False, "include_s3_credentials": False},
            "s3": [],
        }
        (output / "config.json").write_text(json.dumps(safe_config, indent=2), encoding="utf-8")
        (output / "config.rust-listen").write_text(str(port), encoding="ascii")
        (output / "migration-counts.json").write_text(json.dumps(counts, indent=2), encoding="utf-8")
    except BaseException:
        shutil.rmtree(output)
        raise
    return counts


def main():
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, 'reconfigure'):
            stream.reconfigure(encoding='utf-8', errors='backslashreplace')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-config", type=Path, required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--port", type=int, default=18082)
    parser.add_argument("--owner", type=int, help="Override administrator ID in clone")
    args = parser.parse_args()
    counts = prepare(args.source_config, args.binary, args.output, args.port, args.owner)
    print(json.dumps(counts, indent=2))
    print(f"Start: \"{args.output.resolve() / args.binary.name}\" --console --port {args.port}")
    print(f"Open http://127.0.0.1:{args.port}/")
    print("Private rehearsal only. Do not distribute this directory or use it as a production upgrade.")


if __name__ == "__main__":
    main()
