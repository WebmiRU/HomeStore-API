"""End-to-end first-run tests with a dedicated empty PostgreSQL database and signed S3 fixture."""
import argparse
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
from access_permissions_smoke import exercise_access_permissions
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from s3_smoke import ACCESS, SECRET, BUCKET, REGION, PREFIX, verify


def run(binary):
    objects = {}
    denied = True
    errors = []

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def handle_request(self):
            data = self.rfile.read(int(self.headers.get("Content-Length", "0")))
            try:
                verify(self.command, self.path, self.headers, data)
                assert self.path.startswith(PREFIX + "/images/src/homestore-setup-")
                key = self.path
                if self.command == "PUT":
                    if denied:
                        status, data = 403, b""
                    else:
                        objects[key] = data
                        status, data = 200, b""
                elif self.command == "DELETE":
                    objects.pop(key, None)
                    status, data = 204, b""
                else:
                    status, data = (200, objects[key]) if key in objects else (404, b"")
            except Exception as exc:
                errors.append(str(exc) or "Invalid signature")
                status, data = 403, b""
            self.send_response(status)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        do_GET = do_PUT = do_DELETE = handle_request

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        for engine, storage in (("sqlite", "local"), ("postgres", "s3")):
            with tempfile.TemporaryDirectory(prefix="homestore-wizard-") as tmp:
                root = Path(tmp)
                config = root / "config.json"
                log = root / "server.log"
                with socket.socket() as sock:
                    sock.bind(("127.0.0.1", 0))
                    port = sock.getsockname()[1]
                origin = f"http://127.0.0.1:{port}"
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                credentials = dict(email="admin@example.test", password="wizard-password")
                profile = dict(host="127.0.0.1", port=5432, database="homestore_setup",
                               user="homestore", password="probe-password", ssl_mode="disable")
                body = dict(locale="en", single_user_mode=False, database=engine, storage=storage,
                            admin=dict(name="Wizard Admin", **credentials), postgres=profile,
                            s3=dict(endpoint=f"http://127.0.0.1:{server.server_port}", region=REGION,
                                    bucket=BUCKET, path_style=True, access_key=ACCESS, secret_key=SECRET))

                def request(path, data=None, token=None, method=None):
                    headers = {"Content-Type": "application/json"}
                    if token:
                        headers["Authorization"] = "Bearer " + token
                    req = urllib.request.Request(origin + "/api/" + path,
                         data=json.dumps(data).encode() if data is not None else None, headers=headers, method=method)
                    with opener.open(req, timeout=60) as response:
                        raw = response.read()
                        return json.loads(raw) if raw else None

                def reject(path, data, status):
                    try:
                        request(path, data)
                    except urllib.error.HTTPError as error:
                        assert error.code == status, (error.code, error.read())
                    else:
                        raise AssertionError(f"Expected HTTP {status} for {path}")

                def ready(path):
                    for _ in range(160):
                        if proc.poll() is not None:
                            raise RuntimeError(f"Server exited: {proc.returncode}")
                        try:
                            return request(path)
                        except OSError:
                            time.sleep(.25)
                    raise RuntimeError("Server did not start")

                with log.open("wb") as stream:
                    proc = subprocess.Popen([str(binary), "--config", str(config), "--port", str(port)],
                                            cwd=root, stdout=stream, stderr=subprocess.STDOUT)
                    try:
                        assert ready("setup")["required"]
                        assert request("setup")["port"] == port
                        reject("item", None, 503)
                        if engine == "postgres":
                            wrong = dict(body, postgres=dict(profile, password="invalid-password"))
                            reject("setup", wrong, 422)
                            assert not config.exists()
                            reject("setup", body, 422)
                            assert not config.exists()
                            denied = False
                        else:
                            reject("setup", dict(body, admin=dict(name="")), 422)
                            assert not config.exists()
                        # A real conflicting port must be rejected before any DB is written.
                        with socket.socket() as occupied:
                            occupied.bind(("127.0.0.1", 0))
                            occupied.listen()
                            reject("setup", dict(body, listen_port=occupied.getsockname()[1]), 422)
                            assert not config.exists()
                            assert not (root / "data/database.sqlite").exists()
                        with socket.socket() as free:
                            free.bind(("127.0.0.1", 0))
                            selected = free.getsockname()[1]
                        assert selected != port
                        result = request("setup", dict(body, listen_port=selected))
                        assert result["ok"] and result["port"] == selected, result
                        origin = f"http://127.0.0.1:{selected}"
                        assert ready("health")["status"] == "ok"
                        assert config.is_file()
                        assert not config.with_suffix(".setup-pending.json").exists()
                        saved = json.loads(config.read_text(encoding="utf-8"))
                        assert saved["database"]["driver"] == engine
                        assert saved["images"]["type"] == storage
                        assert saved["locale"] == "en"
                        assert saved["listen"] == f"127.0.0.1:{selected}"
                        assert saved["single_user_mode"] is False
                        reject("item", None, 401)
                        login = request("login", credentials)
                        assert login["user"]["id"] == 1
                        assert request("item", token=login["token"])["meta"]["total"] == 0
                        exercise_access_permissions(request, login["token"])
                        assert not objects and not errors, (objects, errors)
                        print(f"First run passed: {engine}/{storage}, multi-user login, failed setup retry.")
                    finally:
                        proc.terminate()
                        try:
                            proc.wait(timeout=10)
                        except subprocess.TimeoutExpired:
                            proc.kill()
                            proc.wait()
                        print(log.read_text(encoding="utf-8", errors="replace"))
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    run(parser.parse_args().binary.resolve())
