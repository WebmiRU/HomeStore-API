"""Independent S3 SigV4 HTTP fixture for the packaged app (no external service)."""
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import threading
import time
import struct
import zlib
import urllib.error
from urllib.parse import parse_qs, quote, urlsplit
from xml.sax.saxutils import escape
import zipfile


ACCESS = "SMOKEKEY"
SECRET = "smoke-test-secret-not-real"
BUCKET = "homestore-test"
REGION = "us-east-1"
PREFIX = "/" + BUCKET


def digest(b):
    return hashlib.sha256(b).hexdigest()


def verify(method, path, headers, body):
    u = urlsplit(path)
    stamp = headers["x-amz-date"]
    assert stamp and len(stamp) == 16 and stamp.endswith("Z")
    content_hash = digest(body)
    assert headers["x-amz-content-sha256"] == content_hash
    signed = "host;x-amz-content-sha256;x-amz-date"
    q = "&".join(
        k + "=" + v
        for k, v in sorted(
            (quote(k, safe="-._~"), quote(v, safe="-._~"))
            for k, vs in parse_qs(u.query, keep_blank_values=True).items()
            for v in vs
        )
    )
    canonical = (
        f"{method}\n{u.path}\n{q}\nhost:{headers['Host']}\n"
        f"x-amz-content-sha256:{content_hash}\nx-amz-date:{stamp}\n\n"
        f"{signed}\n{content_hash}"
    )
    scope = f"{stamp[:8]}/{REGION}/s3/aws4_request"
    msg = f"AWS4-HMAC-SHA256\n{stamp}\n{scope}\n{digest(canonical.encode())}"
    key = ("AWS4" + SECRET).encode()
    for part in (stamp[:8], REGION, "s3", "aws4_request"):
        key = hmac.new(key, part.encode(), hashlib.sha256).digest()
    signature = hmac.new(key, msg.encode(), hashlib.sha256).hexdigest()
    expected = f"AWS4-HMAC-SHA256 Credential={ACCESS}/{scope}, SignedHeaders={signed}, Signature={signature}"
    assert hmac.compare_digest(expected, headers["Authorization"] or "")


def png_fixture():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 64, 64, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\x00" + b"\x17\x35\x64" * 64) * 64))
            + chunk(b"IEND", b""))


def exercise_s3(request, js, item_id, restart, install):
    objects = {}
    errors = []
    calls = []
    fail_put = False
    transient_put = 0
    transient_get = 0

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_):
            pass

        def reply(self, status, body=b"", content_type="application/xml"):
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def handle_request(self):
            nonlocal fail_put, transient_put, transient_get
            body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
            try:
                verify(self.command, self.path, self.headers, body)
            except Exception as exc:
                errors.append(str(exc) or "Invalid signature")
                self.reply(403)
                return
            u = urlsplit(self.path)
            calls.append((self.command, u.path, u.query))
            if self.command == "PUT" and u.path.startswith((PREFIX + "/backups/", PREFIX + "/images/src/")):
                if transient_put:
                    transient_put -= 1
                    self.reply(503)
                    return
                if fail_put:
                    self.reply(403)
                    return
                objects[u.path[len(PREFIX) + 1:]] = body
                self.reply(200)
            elif self.command == "GET" and u.path == PREFIX:
                args = parse_qs(u.query)
                assert args["list-type"] == ["2"] and args["prefix"] == ["backups/"]
                # Force a continuation token with reserved characters.
                token = args.get("continuation-token", [])
                if not token:
                    body = "<IsTruncated>true</IsTruncated><NextContinuationToken>a+b/=</NextContinuationToken>"
                    body += "<Contents><Key>backups/not-a-backup.txt</Key><Size>1</Size></Contents>"
                else:
                    assert token == ["a+b/="]
                    body = "<IsTruncated>false</IsTruncated>"
                    for key, value in objects.items():
                        if not key.startswith("backups/"):
                            continue
                        body += f"<Contents><Key>{escape(key)}</Key><Size>{len(value)}</Size></Contents>"
                self.reply(200, ('<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">' + body + "</ListBucketResult>").encode())
            elif self.command == "GET" and u.path.startswith(PREFIX + "/"):
                if transient_get and u.path.startswith(PREFIX + "/images/src/"):
                    transient_get -= 1
                    self.reply(503)
                    return
                value = objects.get(u.path[len(PREFIX) + 1:])
                if value is None:
                    self.reply(404)
                else:
                    self.reply(200, value, "application/zip")
            else:
                self.reply(400)

        do_GET = handle_request
        do_PUT = handle_request

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        cfg = js("/api/system/settings")["config"]
        cfg["s3"] = [{
            "id": "test-profile", "name": "Smoke S3",
            "endpoint": f"http://127.0.0.1:{server.server_port}",
            "region": REGION, "bucket": BUCKET, "path_style": True,
            "access_key": ACCESS, "secret_key": SECRET
        }]
        cfg["backup"]["type"] = "s3"
        cfg["backup"]["s3_id"] = "test-profile"
        saved = js("/api/system/settings", cfg, "PUT")["config"]
        assert saved["s3"][0]["access_key"] == saved["s3"][0]["secret_key"] == ""
        assert js("/api/system/s3/test-profile/check", {}, "POST")["ok"]
        assert js("/api/system/backups") == []
        opts = {"include_images": True, "include_config": True,
                "include_db_credentials": False, "include_s3_credentials": False}
        before = js(f"/api/item/{item_id}")["data"]["payload"]["quantity"]
        transient_put = 1
        archive = js("/api/system/backups", opts)
        assert transient_put == 0
        key = "backups/" + archive["name"]
        assert key in objects
        data = request("/api/system/backups/" + archive["name"])[1]
        assert data == objects[key]
        entries = js("/api/system/backups")
        assert len(entries) == 1 and entries[0]["name"] == archive["name"] and entries[0]["size"] == len(data)
        with zipfile.ZipFile(io.BytesIO(data)) as z:
            cfg_in_zip = json.loads(z.read("config.json"))
            assert cfg_in_zip["s3"][0]["access_key"] == cfg_in_zip["s3"][0]["secret_key"] == ""
            assert json.loads(z.read("manifest.json"))["format"] == "homestore-backup-v1"
        fail_put = True
        try:
            js("/api/system/backups", opts)
        except urllib.error.HTTPError as error:
            assert error.code == 422, error.read()
        else:
            raise AssertionError("Rejected S3 upload reported success")
        assert len(objects) == 1

        # Background jobs must report the same S3 failure, leave no visible
        # partial archive, and permit an explicit retry after storage recovers.
        def wait_job(job_id, expected):
            deadline = time.monotonic() + 40
            while time.monotonic() < deadline:
                job = next(j for j in js("/api/system/backups/jobs") if j["id"] == job_id)
                if job["status"] == expected:
                    return job
                assert job["status"] in ("queued", "running"), job
                time.sleep(0.1)
            raise AssertionError(f"Backup job {job_id} did not reach {expected}")

        failed_id = js("/api/system/backups/jobs", opts)["id"]
        failed = wait_job(failed_id, "failed")
        assert failed["error"] and not failed["name"], failed
        assert set(objects) == {key}
        assert [x["name"] for x in js("/api/system/backups")] == [archive["name"]]
        fail_put = False
        retried_id = js(f"/api/system/backups/jobs/{failed_id}/retry", {}, "POST")["id"]
        retried = wait_job(retried_id, "completed")
        assert retried["retry_of"] == failed_id and retried["name"], retried
        assert "backups/" + retried["name"] in objects
        assert js(f"/api/item/{item_id}")["data"]["payload"]["quantity"] == before
        js(f"/api/item/{item_id}", {"quantity": before + 1}, "PUT")
        assert js("/api/system/backups/restore?confirm=replace&restore_config=true", data, "POST")["data_restored"]
        assert js(f"/api/item/{item_id}")["data"]["payload"]["quantity"] == before
        # A restore never copies profile credentials out of an archive.
        assert js("/api/system/settings")["config"]["backup"]["type"] == "s3"
        assert not errors, errors
        assert any("continuation-token=a%2Bb%2F%3D" in q for _, _, q in calls)
        print("S3 smoke: signed list, pagination, upload, download, restore, redaction and rejected PUT passed.")

        # Remote originals are included only when explicitly selected. Switching storage does not migrate files.
        fail_put = False
        cfg = js("/api/system/settings")["config"]
        cfg["images"]["type"] = "s3"
        cfg["images"]["s3_id"] = "test-profile"
        assert js("/api/system/settings", cfg, "PUT")["restart_required"]
        restart()
        assert not js("/api/system/settings")["restart_required"]

        def upload(png):
            boundary = "HomeStoreS3ImageSmoke"
            multipart = (
                f"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"remote.png\"\r\n"
                "Content-Type: image/png\r\n\r\n"
            ).encode() + png + f"\r\n--{boundary}--\r\n".encode()
            status, raw, _ = request(f"/api/image/item/{item_id}", multipart, "POST",
                                     "multipart/form-data; boundary=" + boundary)
            assert status in (200, 201)
            return json.loads(raw)["data"]

        png = png_fixture()
        img = upload(png)
        image_url = img["url"]
        image_key = image_url.removeprefix("/files/")
        assert image_key == "images/src/" + digest(png) + ".png"
        assert objects[image_key] == png
        transient_get = 1
        assert request(image_url)[1] == png
        assert transient_get == 0
        assert not (install / "data/files" / image_key).exists()
        thumb_url = "/files/images/src/thumb/22x22_cover/" + digest(png)
        _, thumb, headers = request(thumb_url)
        assert headers["Content-Type"] == "image/webp" and thumb[:4] == b"RIFF"
        count = len(calls)
        assert request(thumb_url)[1] == thumb
        assert len(calls) == count
        assert upload(png)["id"] == img["id"]
        assert sum(1 for method, path, _ in calls if method == "PUT" and path.endswith(image_key)) == 1

        # A corrupt object cannot be served or overwritten by a duplicate upload.
        objects[image_key] = b"corrupt"
        for action in (lambda: request(image_url), lambda: upload(png)):
            try:
                action()
            except urllib.error.HTTPError as error:
                assert error.code == 422, error.read()
            else:
                raise AssertionError("Corrupt image accepted")
        assert objects[image_key] == b"corrupt"
        objects[image_key] = png

        try:
            js("/api/system/backups", opts)
        except urllib.error.HTTPError as error:
            assert error.code == 422, error.read()
        else:
            raise AssertionError("Missing remote original reported as successful backup")
        # Simulate explicitly transferring the pre-existing local originals.
        # Switching a profile alone must never silently move user files.
        for p in (install / "data/files/images/src").iterdir():
            if p.is_file():
                objects["images/src/" + p.name] = p.read_bytes()
        status, stream, headers = request("/api/system/backups/progress", opts, "POST")
        assert status == 200 and headers["Content-Type"].startswith("application/x-ndjson")
        events = [json.loads(line) for line in stream.splitlines()]
        assert events[-1]["type"] == "result", events[-1]
        phases = {e["stage"]: (e["done"], e["total"]) for e in events if e["type"] == "progress"}
        assert list(phases) == ["prepare", "database", "images", "config", "archive", "publish"], phases
        assert all(done == total for done, total in phases.values()), phases
        assert phases["images"][0] >= 2
        full_data = objects["backups/" + events[-1]["name"]]
        with zipfile.ZipFile(io.BytesIO(full_data)) as z:
            assert z.read(image_key) == png
            assert json.loads(z.read("manifest.json"))["image_count"] >= 2
        # A corrupt destination must fail rather than overwrite existing data.
        js(f"/api/item/{item_id}", {"quantity": before + 1}, "PUT")
        objects[image_key] = b"corrupt"
        try:
            js("/api/system/backups/restore?confirm=replace", full_data, "POST")
        except urllib.error.HTTPError as error:
            assert error.code == 422, error.read()
        else:
            raise AssertionError("Corrupt destination overwritten")
        assert objects[image_key] == b"corrupt"
        assert js(f"/api/item/{item_id}")["data"]["payload"]["quantity"] == before + 1
        del objects[image_key]
        assert js("/api/system/backups/restore?confirm=replace", full_data, "POST")["data_restored"]
        assert objects[image_key] == png
        assert js(f"/api/item/{item_id}")["data"]["payload"]["quantity"] == before
        data_only = js("/api/system/backups", {**opts, "include_images": False})
        with zipfile.ZipFile(io.BytesIO(objects["backups/" + data_only["name"]])) as z:
            manifest = json.loads(z.read("manifest.json"))
            assert manifest["image_count"] == 0
            assert not any(n.startswith("images/src/") for n in z.namelist())
            assert "data/image.json" in z.namelist()
        assert request(image_url)[1] == png
        assert not errors, errors
        print("S3 media smoke: restart, upload, read, local thumbnail cache, dedup, corruption refusal, full remote-original backup/restore and data-only backup passed.")
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
