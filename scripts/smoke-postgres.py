"""Start the actual Rust executable with PostgreSQL 19, not an isolated router.
Run only against two dedicated empty CI databases (never a production server).
"""
import argparse
import io
import json
import os
import pathlib
import socket
import sqlite3
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
import zipfile
from pack_smoke import exercise_packs
from stock_contention_smoke import exercise_stock_contention


def run(binary):
    with tempfile.TemporaryDirectory(prefix="homestore-pg-runtime-") as tmp:
        root = pathlib.Path(tmp)
        config = root / "config.json"
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        proc = None
        log = root / "runtime.log"
        profile = dict(host="127.0.0.1", port=5432, database="homestore_runtime",
                       user="homestore", password="probe-password", ssl_mode="disable")
        opts = dict(include_images=True, include_config=True,
                    include_db_credentials=False, include_s3_credentials=False)
        def request(path, data=None, method=None, content_type="application/json", headers=None):
            h = {"Content-Type": content_type}
            h.update(headers or {})
            if data is not None and not isinstance(data, bytes):
                data = json.dumps(data).encode()
            req = urllib.request.Request(origin + path, data=data, method=method, headers=h)
            with urllib.request.urlopen(req, timeout=180) as response:
                return response.read()
        def js(path, data=None, method=None):
            raw = request("/api/" + path, data, method)
            return json.loads(raw) if raw else None
        def stop():
            nonlocal proc
            if proc is not None:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                proc = None
        def start(driver):
            nonlocal proc
            stop()
            with log.open("ab") as out:
                proc = subprocess.Popen([str(binary), "--config", str(config), "--port", str(port)],
                                        cwd=root, stdout=out, stderr=subprocess.STDOUT)
            for _ in range(160):
                if proc.poll() is not None:
                    raise RuntimeError(f"server exited {proc.returncode}")
                try:
                    if not config.exists():
                        try:
                            if js("setup")["required"]:
                                js("setup", {"locale":"ru","single_user_mode":True,"database":"sqlite","storage":"local"}, "POST")
                        except urllib.error.HTTPError as e:
                            if e.code not in (404,503): raise
                    health = js("health")
                    if health["status"] == "ok":
                        assert health.get("database", driver) == driver, health
                        settings = js("system/settings")
                        assert settings["active_driver"] == driver, settings
                        return
                except (OSError, urllib.error.URLError):
                    pass
                time.sleep(0.25)
            raise RuntimeError("server failed to start")
        def rejected(call, code):
            try:
                call()
            except urllib.error.HTTPError as e:
                assert e.code == code, (e.code, e.read())
            else:
                raise AssertionError(f"expected HTTP {code}")
        try:
            start("sqlite")
            assert config.is_file()
            sqlite_path = root / "data/database.sqlite"
            assert sqlite_path.is_file()
            item = js("item", {"title": "Transfer fixture", "quantity": 3})["data"]["payload"]["id"]
            settings = js("system/postgres/profile", profile, "POST")
            assert settings["config"]["database"]["postgres"]["password"] == ""
            copied = js("system/postgres/copy", {"confirm": "copy-to-empty", "target": profile}, "POST")
            assert copied["ok"]
            settings = js("system/settings")["config"]
            settings["database"]["driver"] = "postgres"
            response = js("system/settings", settings, "PUT")
            assert response["restart_required"] and response["active_driver"] == "sqlite"
            start("postgres")
            assert js("system/session")["catalog_write"]
            exercise_packs(request)
            assert js(f"item/{item}")["data"]["payload"]["quantity"] == 3
            # Verify actual PG-only writes and no automatic fallback to SQLite.
            js(f"item/{item}", {"quantity": 7}, "PUT")
            with sqlite3.connect(sqlite_path) as db:
                assert db.execute("SELECT quantity FROM item WHERE id=?", (item,)).fetchone()[0] == 3
            rejected(lambda: request("/api/health", headers={"Host": "example.invalid"}), 403)
            rejected(lambda: request("/api/item", headers={"Origin": "https://example.invalid"}), 403)
            svg = b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1L15 15"/></svg>'
            data = (b'--pgsmoke\r\nContent-Disposition: form-data; name="file"; filename="icon.svg"\r\n'
                    b'Content-Type: image/svg+xml\r\n\r\n' + svg + b'\r\n--pgsmoke--\r\n')
            img = json.loads(request(f"/api/image/item/{item}", data, "POST", "multipart/form-data; boundary=pgsmoke"))["data"]
            assert request(img["url"]) == svg
            # Deliberately exceed the old per-table 64 MiB materialization limit.
            container = os.environ.get("HOMESTORE_TEST_PG_CONTAINER")
            if container:
                def sql(query):
                    return subprocess.check_output(
                        ["docker", "exec", container, "psql", "-U", "homestore",
                         "-d", "homestore_runtime", "-v", "ON_ERROR_STOP=1", "-At", "-c", query],
                        text=True).strip()
                sql("INSERT INTO audit_log(actor_id,owner_id,target_user_id,action,payload,client_ip,user_agent,created_at) "
                    "SELECT 1,1,1,'system.load_fixture',jsonb_build_object('padding',repeat('x',16384),'n',g),"
                    "'127.0.0.1','load fixture',CURRENT_TIMESTAMP FROM generate_series(1,4600) g")
                large_name = js("system/backups", opts, "POST")["name"]
                large_archive = request("/api/system/backups/" + large_name)
                with zipfile.ZipFile(io.BytesIO(large_archive)) as z:
                    assert z.getinfo("data/audit_log.json").file_size > 64 * 1024 * 1024
                sql("DELETE FROM audit_log WHERE action='system.load_fixture'")
                assert sql("SELECT count(*) FROM audit_log WHERE action='system.load_fixture'") == "0"
                assert json.loads(request("/api/system/backups/restore?confirm=replace", large_archive,
                                          "POST", "application/zip"))["data_restored"]
                assert sql("SELECT count(*) FROM audit_log WHERE action='system.load_fixture'") == "4600"
                assert js(f"item/{item}")["data"]["payload"]["quantity"] == 7
                print("PostgreSQL large-table backup and restore passed (>64 MiB).")
            key = img["url"].removeprefix("/files/")
            task = js("system/backups/jobs", opts, "POST")
            assert task["id"]
            for _ in range(200):
                job = next(j for j in js("system/backups/jobs") if j["id"] == task["id"])
                if job["status"] == "completed":
                    assert job["name"]
                    break
                assert job["status"] in ("queued", "running"), job
                time.sleep(0.1)
            else:
                raise AssertionError("backup task did not finish")
            assert config.with_suffix(".backup-jobs.json").is_file()
            events = [json.loads(line) for line in request("/api/system/backups/progress", opts, "POST").splitlines()]
            assert events[-1]["type"] == "result", events[-1]
            phases = {e["stage"]: (e["done"], e["total"]) for e in events if e["type"] == "progress"}
            assert all(done == total for done, total in phases.values()), phases
            name = events[-1]["name"]
            assert name in [a["name"] for a in js("system/backups")]
            archive = request("/api/system/backups/" + name)
            with zipfile.ZipFile(io.BytesIO(archive)) as z:
                assert json.loads(z.read("manifest.json"))["dialect"] == "postgres"
                assert json.loads(z.read("config.json"))["database"]["postgres"]["password"] == ""
                assert z.read(key) == svg
            # A damaged FK must roll back TRUNCATE and all partial inserts.
            out = io.BytesIO()
            with zipfile.ZipFile(io.BytesIO(archive)) as z, zipfile.ZipFile(out, "w") as new:
                for n in z.namelist():
                    raw = z.read(n)
                    if n == "data/item.json":
                        table = json.loads(raw)
                        idx = table["columns"].index("category_id")
                        table["rows"][0][idx] = "999999"
                        raw = json.dumps(table).encode()
                    new.writestr(n, raw)
            js(f"item/{item}", {"quantity": 9}, "PUT")
            for path, body in (
                ("/api/system/backups/restore", archive),
                ("/api/system/backups/restore?confirm=replace", out.getvalue()),
                ("/api/system/backups/restore?confirm=replace", b"not a ZIP"),
            ):
                rejected(lambda: request(path, body, "POST", "application/zip"), 422)
                assert js(f"item/{item}")["data"]["payload"]["quantity"] == 9
                assert request(img["url"]) == svg
            (root / "data/files" / key).unlink()
            result = json.loads(request("/api/system/backups/restore?confirm=replace", archive, "POST", "application/zip"))
            assert result["data_restored"]
            assert js(f"item/{item}")["data"]["payload"]["quantity"] == 7
            assert request(img["url"]) == svg
            start("postgres")
            assert js(f"item/{item}")["data"]["payload"]["quantity"] == 7
            assert request(img["url"]) == svg
            exercise_stock_contention(js, lambda: start("postgres"))
            settings = js("system/settings")["config"]
            settings["database"]["driver"] = "sqlite"
            assert js("system/settings", settings, "PUT")["restart_required"]
            start("sqlite")
            assert js(f"item/{item}")["data"]["payload"]["quantity"] == 3
            # New empty PostgreSQL initializes independently, without copying SQLite.
            profile["database"] = "homestore_runtime_empty"
            settings = js("system/settings")["config"]
            settings["database"]["driver"] = "postgres"
            settings["database"]["postgres"] = profile
            assert js("system/settings", settings, "PUT")["restart_required"]
            start("postgres")
            assert js("item")["meta"]["total"] == 0
            assert js("system/session")["user"]["id"] == 1
            start("postgres")
            assert js("item")["meta"]["total"] == 0
            print("PostgreSQL runtime smoke passed: migrate, switch, real writes, Host/Origin checks, full ZIP, failed restore rollback, successful restore, switch back and fresh initialization.")
        finally:
            stop()
            print(log.read_text(encoding="utf-8", errors="replace"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=pathlib.Path)
    run(parser.parse_args().binary.resolve())
