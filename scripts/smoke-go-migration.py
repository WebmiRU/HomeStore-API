#!/usr/bin/env python3
"""Exercise the actual Rust runtime on an isolated populated Go v16 SQLite clone."""
import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.request
from contextlib import closing

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("migration_rehearsal", ROOT / "scripts/prepare-migration-test.py")
migration = importlib.util.module_from_spec(spec)
spec.loader.exec_module(migration)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def run(binary):
    with tempfile.TemporaryDirectory(prefix="homestore-go-upgrade-") as tmp:
        root = Path(tmp)
        source = root / "go"
        data = source / "data"
        data.mkdir(parents=True)
        db_path = data / "database.sqlite"
        svg = b'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><path d="M1 1L9 9"/></svg>'
        image_hash = hashlib.sha256(svg).hexdigest()
        image_key = f"images/src/{image_hash}.svg"
        with closing(sqlite3.connect(db_path)) as db:
            db.execute("CREATE TABLE homestore_go_migrations(version INTEGER PRIMARY KEY, applied_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP)")
            for n in range(1, 17):
                db.executescript((ROOT / "migrations/sqlite" / f"{n:03}.sql").read_text(encoding="utf-8"))
                db.execute("INSERT INTO homestore_go_migrations(version) VALUES (?)", (n,))
                db.commit()
            db.executescript("""
                INSERT INTO "user"(id,name,email) VALUES(11,'Owner','owner@test.invalid');
                INSERT INTO warehouse(id,user_id,title) VALUES(40,11,'Warehouse');
                INSERT INTO store(id,user_id,title,warehouse_id,warehouse_root_id) VALUES(41,11,'Shelf',40,40);
                INSERT INTO item(id,user_id,title,store_id,quantity) VALUES(60,11,'Bolt',41,2);
                INSERT INTO code(id,user_id,item_id,code) VALUES(70,11,60,'0000123456789');
                INSERT INTO stock_operation(id,user_id,direction,comment,created_at) VALUES(90,11,'replenish','Initial','2026-01-01');
                INSERT INTO stock_operation_item(id,operation_id,item_id,owner_id,item_title,quantity,before,after,reversed_quantity)
                    VALUES(100,90,60,11,'Bolt',2,0,2,0);
            """)
            # Both Go and Rust require content-addressed SHA-256 original names.
            db.execute("INSERT INTO image(id,path,sha256,mime) VALUES(80,?,?,'image/svg+xml')", (image_key, image_hash))
            db.execute("INSERT INTO image_m2m_item(item_id,image_id,alt,weight) VALUES(60,80,'Original',0)")
            db.commit()
            assert db.execute("PRAGMA foreign_key_check").fetchone() is None
        image = data / "files" / image_key
        image.parent.mkdir(parents=True)
        image.write_bytes(svg)
        source_config = source / "config.json"
        source_config.write_text(json.dumps({
            "version": 1, "single_user_mode": True, "admin_user_id": 11,
            "listen": "127.0.0.1:8081", "lan_ip": "192.168.1.1",
            "database": {"driver": "sqlite", "sqlite_path": "data/database.sqlite", "postgres": {"password": "PRIVATE"}},
            "images": {"type": "local", "path": "data/files"},
            "backup": {"type": "s3", "s3_id": "external"},
            "s3": [{"id": "external", "secret_key": "PRIVATE"}]
        }), encoding="utf-8")
        originals = {p: digest(p) for p in (db_path, image, source_config)}
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        destination = root / "rust"
        counts = migration.prepare(source_config, binary, destination, port)
        assert counts["item"] == 1 and counts["stock_operation_item"] == 1
        config = json.loads((destination / "config.json").read_text(encoding="utf-8"))
        assert config["lan_ip"] is None and not config["s3"] and config["backup"]["type"] == "local"
        assert "PRIVATE" not in json.dumps(config)
        assert (destination / "data/files" / image_key).read_bytes() == image.read_bytes()
        try:
            migration.prepare(source_config, binary, destination, port)
        except FileExistsError:
            pass
        else:
            raise AssertionError("Existing migration destination was overwritten")
        try:
            migration.prepare(source_config, binary, source / "dangerous", port)
        except ValueError:
            pass
        else:
            raise AssertionError("Nested source destination was accepted")
        log = root / "server.log"
        url = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        def request(path, body=None, method=None):
            data = json.dumps(body).encode() if body is not None else None
            req = urllib.request.Request(url + path, data=data, method=method, headers={"Content-Type": "application/json"})
            with opener.open(req, timeout=5) as response:
                return response.read()
        def js(path, body=None, method=None):
            return json.loads(request(path, body, method))
        with log.open("wb") as stream:
            proc = subprocess.Popen([str(destination / binary.name), "--console", "--port", str(port)],
                                    cwd=destination, stdout=stream, stderr=subprocess.STDOUT)
            try:
                for _ in range(160):
                    if proc.poll() is not None:
                        raise AssertionError(f"Migration runtime exited: {proc.returncode}")
                    try:
                        if js("/api/health")["status"] == "ok":
                            break
                    except OSError:
                        time.sleep(.25)
                else:
                    raise AssertionError("Migration runtime startup timeout")
                card = js("/api/item/60")["data"]
                assert card["payload"]["quantity"] == 2 and card["codes"] == ["0000123456789"]
                assert card["images"][0]["id"] == 80
                assert card["images"][0]["url"] == "/files/" + image_key
                assert request(card["images"][0]["url"]) == image.read_bytes()
                assert js("/api/item/60/movements")["meta"]["total"] == 1
                js("/api/operation", {"type": "operation.replenish", "payload": [
                    {"item_id": 60, "code": "0000123456789", "quantity": 1}]})
                assert js("/api/item/60")["data"]["payload"]["quantity"] == 3
            finally:
                proc.terminate()
                proc.wait(timeout=20)
        with closing(sqlite3.connect(destination / "data/database.sqlite")) as db:
            assert db.execute("SELECT max(version) FROM migrations").fetchone()[0] == 30
            assert not db.execute("SELECT 1 FROM sqlite_schema WHERE name IN (\'homestore_go_migrations\',\'rust_image_upload\')").fetchone()
            assert db.execute("PRAGMA foreign_key_check").fetchone() is None
        assert all(digest(p) == expected for p, expected in originals.items()), "Source changed"
        print("Go v16 migration rehearsal passed: isolated source, stock, history, image and native writes.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    run(parser.parse_args().binary.resolve())
