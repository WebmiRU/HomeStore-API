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
import sys
from s3_smoke import exercise_s3
from pack_smoke import exercise_packs
from stock_contention_smoke import exercise_stock_contention


def main():
    # Windows CI redirects stdout to a legacy code page; diagnostic paths can be Unicode.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="backslashreplace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve()
    with tempfile.TemporaryDirectory(prefix="homestore-rust-smoke-") as tmp:
        root = Path(tmp)
        install = root / "HomeStore тест install"
        install.mkdir()
        executable = install / binary.name
        shutil.copy2(binary, executable)
        for directory in ("frontend", "fonts"):
            shutil.copytree(binary.parent / "data" / directory, install / "data" / directory)
        # Exercise the actual shipped language files when present.
        packaged_locales = binary.parent / "data/locales"
        if packaged_locales.is_dir():
            shutil.copytree(packaged_locales, install / "data/locales")
        # Start from another working directory; portable config must stay with EXE.
        cwd = root / "другой working dir"
        cwd.mkdir()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

        def request(path, data=None, method=None, content_type="application/json", timeout=30):
            if data is not None and not isinstance(data, bytes):
                data = json.dumps(data, ensure_ascii=False).encode()
            req = urllib.request.Request(origin + path, data=data, method=method,
                                         headers={"Content-Type": content_type})
            print(f"{method or ('POST' if data is not None else 'GET')} {path}", flush=True)
            with opener.open(req, timeout=timeout) as res:
                return res.status, res.read(), res.headers

        def js(path, data=None, method=None):
            raw = request(path, data, method)[1]
            return json.loads(raw) if raw else None

        log = root / "server.log"
        with log.open("wb") as stream:
            proc = subprocess.Popen([str(executable), "--port", str(port), "--console"],
                                    cwd=cwd, stdout=stream, stderr=subprocess.STDOUT)
            def wait_ready():
                deadline = time.monotonic() + 40
                while time.monotonic() < deadline:
                    if proc.poll() is not None:
                        raise RuntimeError(f"Server exited: {proc.returncode}")
                    try:
                        if json.loads(request("/api/health", timeout=2)[1])["status"] == "ok":
                            break
                    except OSError:
                        time.sleep(0.25)
                else:
                    raise RuntimeError("Server did not start")

            def restart():
                nonlocal proc
                proc.terminate()
                proc.wait(timeout=10)
                proc = subprocess.Popen([str(executable), "--port", str(port), "--console"],
                                        cwd=cwd, stdout=stream, stderr=subprocess.STDOUT)
                wait_ready()

            try:
                deadline = time.monotonic() + 40
                while time.monotonic() < deadline:
                    if proc.poll() is not None:
                        raise RuntimeError(f"Server exited: {proc.returncode}")
                    try:
                        if json.loads(request("/api/setup", timeout=2)[1])["required"]:
                            break
                    except OSError:
                        time.sleep(.25)
                else:
                    raise RuntimeError("Initial setup did not start")
                assert not (install / "config.json").exists()
                assert b'HomeStore' in request("/setup.html")[1]
                assert js("/locales/ru.json")["setup.title"]
                assert js("/locales/en.json")["setup.title"]
                # A user dictionary overrides a stock key, inherits missing keys,
                # and a new language becomes available without rebuilding Nuxt.
                locale_dir = install / "data/locales"
                locale_dir.mkdir(exist_ok=True)
                ru = locale_dir / "ru.json"
                ru.write_text(json.dumps({"setup.title":"Editable locale"}), encoding="utf-8")
                assert js("/locales/ru.json")["setup.title"] == "Editable locale"
                assert js("/locales/ru.json")["setup.checking"]
                (locale_dir / "et.json").write_text(json.dumps({"_name":"Eesti","setup.title":"Tere"}), encoding="utf-8")
                assert any(x["value"] == "et" for x in js("/locales/index.json"))
                assert js("/locales/et.json")["setup.title"] == "Tere"
                ru.write_text("invalid json", encoding="utf-8")
                assert js("/locales/ru.json")["setup.title"] != "Editable locale"
                ru.unlink()
                try:
                    js("/api/item")
                    raise AssertionError("Inventory API was available before setup")
                except urllib.error.HTTPError as error:
                    assert error.code == 503
                try:
                    js("/api/setup", {"locale":"ru","single_user_mode":True,"database":"invalid","storage":"local"})
                    raise AssertionError("Invalid setup accepted")
                except urllib.error.HTTPError as error:
                    assert error.code == 422
                assert not (install / "config.json").exists()
                assert js("/api/setup", {"locale":"ru","single_user_mode":True,"database":"sqlite","storage":"local"})["ok"]
                wait_ready()
                assert not (cwd / "config.json").exists()
                assert not (cwd / "data").exists()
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
                exercise_packs(lambda *args: request(*args)[1])
                item = js("/api/item", {"title": "Болт М6", "quantity": 3,
                                       "codes": ["0123456789012"]})
                iid = item["data"]["payload"]["id"]
                assert js("/api/code/search?q=0123456789012")["data"]["payload"]["id"] == iid

                # Exercise the actual release routes used by the original Go/Nuxt
                # UI. All list endpoints must return JSON, even on a fresh DB.
                for path in (
                    "/item", "/unit", "/unit/all", "/property-group", "/property-group/all",
                    "/dictionary", "/dictionary/all", "/property", "/property/all",
                    "/user", "/user/all", "/warehouse", "/warehouse/all", "/vendor",
                    "/vendor/all", "/category", "/category/all", "/store", "/store/all",
                    "/label-list", "/label-list/all", "/label-preset", "/font/all",
                    "/stock-operation", "/audit-log", "/trash/item",
                ):
                    result = js("/api" + path)
                    assert isinstance(result["data"], list), path
                for path in ("/api/option", "/api/access", "/api/trash/counts",
                             "/api/code/orphans", "/api/stock-operation/summary",
                             "/api/audit-log/stats"):
                    assert isinstance(js(path), dict), path
                for path in ("/api/code", "/api/code/uuid"):
                    code = request(path)[1].decode()
                    assert re.fullmatch(r"[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}", code), code

                def create_entity(kind, data):
                    return js("/api/" + kind, data)["data"]["id"]

                warehouse = create_entity("warehouse", {"title": "Склад"})
                shelf = create_entity("store", {"title": "Полка", "warehouse_id": warehouse})
                drawer = create_entity("store", {"title": "Ящик", "parent_id": shelf})
                parent = create_entity("category", {"title": "Метизы"})
                child = create_entity("category", {"title": "Болты", "parent_id": parent})
                js(f"/api/item/{iid}", {"store_id": drawer, "category_id": child}, "PUT")
                assert js(f"/api/category/{parent}")["data"]["items_count"] == 0
                assert js(f"/api/category/{parent}")["data"]["items_total"] == 1
                assert js(f"/api/category/{child}")["data"]["items_total"] == 1
                assert js(f"/api/warehouse/{warehouse}/contents")["data"]["items_total"] == 1
                assert js(f"/api/store/{shelf}/contents")["data"]["items_total"] == 1
                assert js(f"/api/store/{drawer}/contents/items")["data"][0]["id"] == iid
                assert isinstance(js(f"/api/category/{parent}/properties")["data"], list)

                # Upload an original SVG, attach it, and verify exact bytes.
                svg = b'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M1 1L15 15"/></svg>'
                boundary = "HomeStoreSmokeBoundary"
                multipart = (
                    f"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"bolt.svg\"\r\n"
                    "Content-Type: image/svg+xml\r\n\r\n"
                ).encode() + svg + f"\r\n--{boundary}--\r\n".encode()
                status, raw, _ = request(f"/api/image/item/{iid}", multipart, "POST",
                                         "multipart/form-data; boundary=" + boundary)
                assert status == 201
                img = json.loads(raw)["data"]
                image_url = img["url"]
                assert request(image_url)[1] == svg
                js(f"/api/image/item/{iid}/image/{img['id']}/alt", {"alt": "Болт"}, "PATCH")
                assert js(f"/api/item/{iid}")["data"]["images"][0]["alt"] == "Болт"

                # Create a set using the restored system preset and print it.
                label_set = create_entity("label-list", {"title": "Smoke labels", "label_preset_id": 1})
                js(f"/api/label-list/{label_set}/item/{iid}", {}, "POST")
                assert request(f"/api/label-list/{label_set}/generate")[1].startswith(b"%PDF-")
                blanks = js("/api/label-list/blank", {"label_preset_id": 1})["data"]
                assert blanks["codes_count"] == 187
                assert request(f"/api/label-list/{blanks['id']}/generate")[1].startswith(b"%PDF-")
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
                    assert z.read(image_url.removeprefix("/files/")) == svg
                js(f"/api/item/{iid}", {"title": "Changed", "quantity": 9}, "PUT")
                assert balance() == 9
                # A restore without confirmation or with broken references must
                # preserve the current records, movement history and originals.
                changed_journal = js(journal_path)["meta"]["total"]
                broken = io.BytesIO()
                with zipfile.ZipFile(io.BytesIO(archive)) as original_zip, zipfile.ZipFile(broken, "w") as damaged:
                    for name in original_zip.namelist():
                        raw = original_zip.read(name)
                        if name == "data/item.json":
                            table = json.loads(raw)
                            idx = table["columns"].index("category_id")
                            id_idx = table["columns"].index("id")
                            row = next(r for r in table["rows"] if int(r[id_idx]) == iid)
                            row[idx] = "999999"
                            raw = json.dumps(table).encode()
                        damaged.writestr(name, raw)
                for path, body in (
                    ("/api/system/backups/restore", archive),
                    ("/api/system/backups/restore?confirm=replace", broken.getvalue()),
                    ("/api/system/backups/restore?confirm=replace", b"not a ZIP"),
                ):
                    try:
                        request(path, body, "POST", "application/zip")
                    except urllib.error.HTTPError as error:
                        assert error.code == 422, error.read()
                    else:
                        raise AssertionError("Invalid restore unexpectedly succeeded")
                    assert balance() == 9
                    assert js(f"/api/item/{iid}")["data"]["payload"]["title"] == "Changed"
                    assert js(journal_path)["meta"]["total"] == changed_journal
                    assert request(image_url)[1] == svg
                request(f"/api/image/item/{iid}/image/{img['id']}", method="DELETE")
                assert not js(f"/api/item/{iid}")["data"]["images"]
                # Simulate lost originals too, not only detached DB rows.
                (install / "data/files" / image_url.removeprefix("/files/")).unlink()
                restored = js("/api/system/backups/restore?confirm=replace", archive, "POST")
                assert restored["data_restored"]
                assert js(f"/api/item/{iid}")["data"]["payload"]["title"] == "Болт М6"
                assert balance() == 5
                assert request(image_url)[1] == svg
                assert js(f"/api/item/{iid}")["data"]["images"][0]["alt"] == "Болт"
                assert js(f"/api/category/{parent}")["data"]["items_total"] == 1
                assert js(f"/api/warehouse/{warehouse}/contents")["data"]["items_total"] == 1
                assert js(journal_path)["meta"]["total"] == journal_count
                assert bottle_total() == 20
                assert js(f"/api/item/{bid}")["data"]["payload"]["quantity"] == 4
                restart()
                assert balance() == 5
                assert request(image_url)[1] == svg
                assert js(journal_path)["meta"]["total"] == journal_count
                assert bottle_total() == 20
                print("Portable smoke: first launch, local font, ordinary/partial stock, reversals, norm change, PDF, backup/restore passed.")
                exercise_stock_contention(lambda path, data=None, method=None: js("/api/" + path, data, method), restart)
                exercise_s3(request, js, iid, restart, install)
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
