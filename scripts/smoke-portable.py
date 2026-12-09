#!/usr/bin/env python3
"""Exercise the portable binary and static SPA on their native OS."""
import argparse
import json
import os
from pathlib import Path
import re
import socket
import shutil
import sqlite3
from contextlib import closing
import io
import zipfile
import urllib.error
import subprocess
import tempfile
import time
import urllib.request


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    if not binary.is_file():
        raise SystemExit(f"missing executable: {binary}")
    if os.name != "nt":
        binary.chmod(0o755)
    with tempfile.TemporaryDirectory(prefix="homestore-smoke-") as directory:
        root = Path(directory)
        # Copy only distribution files; runtime configuration/data must be generated.
        copied = root / binary.name
        shutil.copy2(binary, copied)
        frontend = binary.parent / "data" / "frontend"
        assert (frontend / "index.html").is_file(), "missing packaged frontend"
        shutil.copytree(frontend, root / "data" / "frontend")
        fonts = binary.parent / "data" / "fonts"
        assert (fonts / "robotocondensedb.z").is_file(), "missing packaged PDF fonts"
        shutil.copytree(fonts, root / "data" / "fonts")
        binary = copied
        subprocess.run([str(binary), "-init-sqlite"], cwd=root, check=True, timeout=30)
        initial = json.loads((root / "config.json").read_text(encoding="utf-8"))
        assert initial["database"]["sqlite_path"] == "data/database.sqlite"
        assert initial["listen"] == "127.0.0.1:8081"
        assert initial["single_user_mode"] is True
        assert (root / "data/database.sqlite").is_file()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        config = root / "config.json"
        config.write_text(
            json.dumps(
                {
                    "listen": f"127.0.0.1:{port}",
                    "database": {"driver": "sqlite", "sqlite_path": "smoke.sqlite"},
                    "console_colors": False,
                    "single_user_mode": False,
                }
            ),
            encoding="utf-8",
        )
        subprocess.run(
            [
                str(binary),
                "-config",
                str(config),
                "-bootstrap-user",
                "-name",
                "Smoke User",
                "-email",
                "smoke@example.test",
            ],
            input="smoke-password\n",
            text=True,
            cwd=root,
            check=True,
            timeout=30,
        )
        with closing(sqlite3.connect(root / "smoke.sqlite")) as db, db:
            db.execute(
                "INSERT INTO \"user\"(id,name,email) VALUES(999,'Second User','second@example.test')"
            )
            db.execute("INSERT INTO user_token(user_id,token) VALUES(999,'fixture-second-token')")
        origin = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

        def request(path, data=None, token=None, method=None, timeout=30):
            headers = {"Accept": "application/json"} if path.startswith("/api/") else {}
            if data is not None:
                headers["Content-Type"] = "application/json"
            if token:
                headers["Authorization"] = "Bearer " + token
            req = urllib.request.Request(
                origin + path,
                data=json.dumps(data).encode() if data is not None else None,
                headers=headers,
                method=method,
            )
            with opener.open(req, timeout=timeout) as response:
                return response.read(), response.headers

        log = root / "server.log"
        with log.open("wb") as stream:
            proc = subprocess.Popen(
                [str(binary), "-config", str(config), *(["-console"] if os.name == "nt" else [])],
                cwd=root,
                stdout=stream,
                stderr=subprocess.STDOUT,
            )
            try:
                for _ in range(60):
                    if proc.poll() is not None:
                        raise RuntimeError(f"server exited: {proc.returncode}")
                    try:
                        health, _ = request("/api/health")
                        break
                    except OSError:
                        time.sleep(0.25)
                else:
                    raise RuntimeError("health endpoint did not become ready")
                assert json.loads(health)["status"] == "ok"
                html, headers = request("/")
                assert "text/html" in headers.get("Content-Type", "")
                asset = re.search(rb'(?:src|href)="(/_nuxt/[^"]+\.(?:js|css))"', html)
                assert asset, "compiled frontend asset missing"
                body, _ = request(asset.group(1).decode())
                assert body, "compiled frontend asset empty"
                assert html == (root / "data/frontend/index.html").read_bytes()
                deep, headers = request("/item/123")
                assert deep and "text/html" in headers.get("Content-Type", "")
                result, _ = request(
                    "/api/login", {"email": "smoke@example.test", "password": "smoke-password"}
                )
                token = json.loads(result)["token"]
                assert re.fullmatch(r"[a-f0-9]{128}", token)
                for path in (
                    "/api/unit/all",
                    "/api/warehouse/all",
                    "/api/category/all",
                    "/api/vendor/all",
                ):
                    data, _ = request(path, token=token)
                    assert json.loads(data)["data"] == [], path
                svg = b'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>'
                boundary = "HomeStoreSmokeBoundary"
                upload = (
                    f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="red.svg"\r\nContent-Type: image/svg+xml\r\n\r\n'.encode()
                    + svg
                    + f"\r\n--{boundary}--\r\n".encode()
                )
                req = urllib.request.Request(
                    origin + "/api/image",
                    data=upload,
                    headers={
                        "Authorization": "Bearer " + token,
                        "Content-Type": "multipart/form-data; boundary=" + boundary,
                        "Accept": "application/json",
                    },
                )
                with opener.open(req, timeout=15) as response:
                    assert response.status == 201
                    image = json.load(response)["data"]
                for path in (image["url"], "/api/image/48x48_cover/" + image["sha256"]):
                    body, headers = request(path)
                    assert body == svg and headers.get("Content-Type") == "image/svg+xml", path
                    assert headers.get("X-Content-Type-Options") == "nosniff"
                pdf, headers = request(
                    "/api/label/generate",
                    {
                        "labels": [
                            {"code": "018f0000-0000-7000-8000-000000000001", "title": "Гайка М8"}
                        ]
                    },
                    token=token,
                )
                assert (
                    pdf.startswith(b"%PDF-")
                    and b"%%EOF" in pdf
                    and headers.get("Content-Type") == "application/pdf"
                )
                access, _ = request("/api/system/access", token=token)
                assert json.loads(access)["allowed"] is True
                access, _ = request("/api/system/access", token="fixture-second-token")
                assert json.loads(access)["allowed"] is False
                for denied_token, expected in ((None, 401), ("fixture-second-token", 403)):
                    try:
                        request("/api/system/settings", token=denied_token)
                    except urllib.error.HTTPError as error:
                        assert error.code == expected, error.code
                    else:
                        raise AssertionError("system settings accessible to unauthorized user")
                data, _ = request("/api/system/settings", token=token)
                settings = json.loads(data)["config"]
                assert settings["listen"] == f"127.0.0.1:{port}"
                assert settings["backup"]["include_config"] is True
                assert settings["backup"]["include_db_credentials"] is False
                assert settings["backup"]["include_s3_credentials"] is False
                settings["backup"]["path"] = "backups-test"
                data, _ = request("/api/system/settings", settings, token, method="PUT")
                assert json.loads(data)["restart_required"] is False
                assert (
                    json.loads(config.read_text(encoding="utf-8"))["backup"]["path"]
                    == "backups-test"
                )
                data, _ = request(
                    "/api/system/backups",
                    {"include_images": True, "include_config": True},
                    token=token,
                )
                name = json.loads(data)["name"]
                data, _ = request("/api/system/backups", token=token)
                assert any(row["name"] == name for row in json.loads(data))
                archive, _ = request("/api/system/backups/" + name, token=token)
                with zipfile.ZipFile(io.BytesIO(archive)) as z:
                    manifest = json.loads(z.read("manifest.json"))
                    assert manifest["format"] == "homestore-backup-v1"
                    assert manifest["image_count"] == 1
                    assert z.read("images/src/" + image["sha256"] + ".svg") == svg
                    assert "config.json" in z.namelist()
                req = urllib.request.Request(
                    origin + "/api/system/backups/restore?confirm=replace&restore_config=true",
                    data=archive,
                    headers={"Authorization": "Bearer " + token, "Content-Type": "application/zip"},
                    method="POST",
                )
                with opener.open(req, timeout=30) as response:
                    assert json.load(response)["data_restored"]
                try:
                    request("/api/system/access", token=token)
                except urllib.error.HTTPError as error:
                    assert error.code == 401
                else:
                    raise AssertionError("session survived restore")
                result, _ = request(
                    "/api/login", {"email": "smoke@example.test", "password": "smoke-password"}
                )
                token = json.loads(result)["token"]
                data, _ = request("/api/system/access", token=token)
                assert json.loads(data)["allowed"] is True
                assert request(image["url"])[0] == svg
                print("Native binary smoke test passed (config, permissions, ZIP backup/restore)")
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
        print(log.read_text(encoding="utf-8", errors="replace"))


if __name__ == "__main__":
    main()
