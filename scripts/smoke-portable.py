#!/usr/bin/env python3
"""Native end-to-end smoke test of the packaged release in an empty directory."""
import argparse
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request
import urllib.error
import zipfile
import io
import os


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    with tempfile.TemporaryDirectory(prefix="homestore-rust-smoke-") as tmp:
        root = Path(tmp)
        install = root / "install"
        install.mkdir()
        executable = install / binary.name
        shutil.copy2(binary, executable)
        for directory in ("frontend", "fonts"):
            shutil.copytree(binary.parent / "data" / directory, install / "data" / directory)
        # Start from another working directory; portable config must stay with EXE.
        cwd = root / "different-cwd"
        cwd.mkdir()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

        def request(path, data=None, method=None, content_type="application/json"):
            if data is not None and not isinstance(data, bytes):
                data = json.dumps(data, ensure_ascii=False).encode()
            req = urllib.request.Request(origin + path, data=data, method=method,
                                         headers={"Content-Type": content_type})
            with opener.open(req, timeout=30) as res:
                return res.status, res.read(), res.headers

        def js(path, data=None, method=None):
            return json.loads(request(path, data, method)[1])

        log = root / "server.log"
        with log.open("wb") as stream:
            proc = subprocess.Popen([str(executable), "--port", str(port), "--console"],
                                    cwd=cwd, stdout=stream, stderr=subprocess.STDOUT)
            try:
                for _ in range(120):
                    if proc.poll() is not None:
                        raise RuntimeError(f"Server exited: {proc.returncode}")
                    try:
                        if js("/api/health")["status"] == "ok":
                            break
                    except OSError:
                        time.sleep(0.25)
                else:
                    raise RuntimeError("Server did not start")
                assert (install / "config.json").is_file()
                assert (install / "data" / "database.sqlite").is_file()
                assert not (cwd / "config.json").exists()
                _, html, headers = request("/")
                assert "text/html" in headers["Content-Type"]
                assert html == (install / "data" / "frontend" / "index.html").read_bytes()
                asset = re.search(rb'(?:src|href)="(/_nuxt/[^"]+\.(?:js|css))"', html)
                assert asset and request(asset.group(1).decode())[1]
                assert request("/items/1?tab=images")[0] == 200
                assert js("/api/system/session")["single_user_mode"] is True
                item = js("/api/item", {"title": "Болт М6", "quantity": 3,
                                       "codes": ["0123456789012"]})
                iid = item["data"]["payload"]["id"]
                assert js("/api/code/search?q=0123456789012")["data"]["payload"]["id"] == iid
                _, pdf, h = request("/api/label/generate", {
                    "labels": [{"code": "0123456789012", "title": "Болт М6"}],
                    "options": {}
                })
                assert pdf.startswith(b"%PDF-") and h["Content-Type"] == "application/pdf"
                backup = js("/api/system/backups", {"include_images": True,
                             "include_config": True, "include_db_credentials": False,
                             "include_s3_credentials": False})
                _, archive, _ = request("/api/system/backups/" + backup["name"])
                with zipfile.ZipFile(io.BytesIO(archive)) as z:
                    manifest = json.loads(z.read("manifest.json"))
                    assert manifest["format"] == "homestore-backup-v1"
                    assert "config.json" in z.namelist()
                js(f"/api/item/{iid}", {"title": "Changed"}, "PUT")
                restored = js("/api/system/backups/restore?confirm=replace", archive, "POST")
                assert restored["data_restored"]
                assert js(f"/api/item/{iid}")["data"]["payload"]["title"] == "Болт М6"
                print("Portable smoke: first launch, assets, item, PDF, backup/restore passed.")
            finally:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
                stream.flush()
                print(log.read_text(encoding="utf-8", errors="replace"))


if __name__ == "__main__":
    main()
