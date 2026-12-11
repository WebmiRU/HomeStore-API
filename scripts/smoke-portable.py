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
                # The bundled font must be served from the installed SPA,
                # not a Google endpoint at runtime.
                status, font, headers = request("/fonts/UbuntuCondensed-Regular.ttf")
                assert status == 200 and font[:4] == b"\x00\x01\x00\x00"
                assert font == (install / "data/frontend/fonts/UbuntuCondensed-Regular.ttf").read_bytes()
                assert "html" not in headers["Content-Type"]
                assert (install / "data/frontend/fonts/UFL.txt").is_file()
                assert request("/items/1?tab=images")[0] == 200
                assert js("/api/system/session")["single_user_mode"] is True
                item = js("/api/item", {"title": "Болт М6", "quantity": 3,
                                       "codes": ["0123456789012"]})
                iid = item["data"]["payload"]["id"]
                assert js("/api/code/search?q=0123456789012")["data"]["payload"]["id"] == iid
                def balance():
                    return js(f"/api/item/{iid}")["data"]["payload"]["quantity"]

                def operation(kind, quantity):
                    return js("/api/operation", {"type": "operation." + kind, "payload": [
                        {"code": "0123456789012", "item_id": iid, "quantity": quantity}
                    ]})["operation"]

                original = operation("writeoff", 2)
                assert balance() == 1
                operation("replenish", 3)
                assert balance() == 4
                original_id = original["id"]
                original_row = original["rows"][0]["id"]
                js(f"/api/stock-operation/{original_id}/reverse", {"rows": [
                    {"row_id": original_row, "quantity": 1}
                ]})
                assert balance() == 5
                detail = js(f"/api/stock-operation/{original_id}")["data"]
                assert detail["rows"][0]["remaining"] == 1
                journal_path = f"/api/item/{iid}/movements"
                before = js(journal_path)["meta"]["total"]
                try:
                    js("/api/operation", {"type": "operation.writeoff", "payload": [
                        {"code": "0123456789012", "item_id": iid, "quantity": 3},
                        {"code": "0123456789012", "item_id": iid, "quantity": 3}
                    ]})
                except urllib.error.HTTPError as error:
                    assert error.code == 422, error.read()
                else:
                    raise AssertionError("Overdraw accepted")
                assert balance() == 5 and js(journal_path)["meta"]["total"] == before
                correction = js("/api/operation/correction", {"payload": [
                    {"item_id": iid, "quantity": 7}
                ]})["data"]
                assert balance() == 7
                js(f"/api/stock-operation/{correction['id']}/reverse", {"rows": [
                    {"row_id": correction["rows"][0]["id"], "quantity": 2}
                ]})
                assert balance() == 5
                journal_count = js(journal_path)["meta"]["total"]

                # Consume and return a fractional amount; changing the norm
                # with recalculate must preserve the total amount on hand.
                prop_id = js("/api/property", {"title": "Объём", "type": "float"})["data"]["id"]
                bottle = js("/api/item", {
                    "title": "Бутылка", "quantity": 2, "codes": ["bottle-smoke"],
                    "properties": [{"property_id": prop_id, "values": [{"value": "10"}]}],
                    "partial_properties": [{"property_id": prop_id, "step": 0.1}]
                })["data"]
                bid = bottle["payload"]["id"]

                def bottle_total():
                    return js(f"/api/item/{bid}")["data"]["partial"][0]["total"]

                assert bottle_total() == 20
                movement = js("/api/operation", {"type": "operation.writeoff", "payload": [{
                    "code": "bottle-smoke", "parts": [{"property_id": prop_id, "amount": 0.3}]
                }]})["operation"]
                assert bottle_total() == 19.7
                rid = movement["rows"][0]["id"]
                js(f"/api/stock-operation/{movement['id']}/reverse", {"rows": [
                    {"row_id": rid, "quantity": 1, "amount": 0.1}
                ]})
                remaining = js(f"/api/stock-operation/{movement['id']}")["data"]["rows"][0]["remaining"]
                assert remaining == 0.2
                js(f"/api/stock-operation/{movement['id']}/reverse", {"rows": [
                    {"row_id": rid, "quantity": 1, "amount": remaining}
                ]})
                assert bottle_total() == 20
                js(f"/api/item/{bid}", {
                    "properties": [{"property_id": prop_id, "values": [{"value": "5"}]}],
                    "partial_norms": {str(prop_id): "recalculate"}
                }, "PUT")
                assert bottle_total() == 20
                assert js(f"/api/item/{bid}")["data"]["payload"]["quantity"] == 4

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
                js(f"/api/item/{iid}", {"title": "Changed", "quantity": 9}, "PUT")
                assert balance() == 9
                restored = js("/api/system/backups/restore?confirm=replace", archive, "POST")
                assert restored["data_restored"]
                assert js(f"/api/item/{iid}")["data"]["payload"]["title"] == "Болт М6"
                assert balance() == 5
                assert js(journal_path)["meta"]["total"] == journal_count
                assert bottle_total() == 20
                assert js(f"/api/item/{bid}")["data"]["payload"]["quantity"] == 4
                print("Portable smoke: first launch, local font, ordinary/partial stock, reversals, norm change, PDF, backup/restore passed.")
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
