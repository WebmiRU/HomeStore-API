"""Independent S3 SigV4 HTTP fixture for the packaged app (no external service)."""
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import threading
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


def exercise_s3(request, js, item_id):
    objects = {}
    errors = []
    calls = []
    fail_put = False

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
            nonlocal fail_put
            body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
            try:
                verify(self.command, self.path, self.headers, body)
            except Exception as exc:
                errors.append(str(exc) or "Invalid signature")
                self.reply(403)
                return
            u = urlsplit(self.path)
            calls.append((self.command, u.path, u.query))
            if self.command == "PUT" and u.path.startswith(PREFIX + "/backups/"):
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
                        body += f"<Contents><Key>{escape(key)}</Key><Size>{len(value)}</Size></Contents>"
                self.reply(200, ('<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">' + body + "</ListBucketResult>").encode())
            elif self.command == "GET" and u.path.startswith(PREFIX + "/"):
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
        archive = js("/api/system/backups", opts)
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
        js(f"/api/item/{item_id}", {"quantity": before + 1}, "PUT")
        assert js("/api/system/backups/restore?confirm=replace&restore_config=true", data, "POST")["data_restored"]
        assert js(f"/api/item/{item_id}")["data"]["payload"]["quantity"] == before
        # A restore never copies profile credentials out of an archive.
        assert js("/api/system/settings")["config"]["backup"]["type"] == "s3"
        assert not errors, errors
        assert any("continuation-token=a%2Bb%2F%3D" in q for _, _, q in calls)
        print("S3 smoke: signed list, pagination, upload, download, restore, redaction and rejected PUT passed.")
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=5)
