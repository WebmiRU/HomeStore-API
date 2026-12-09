#!/usr/bin/env python3
"""Exercise the actual embedded binary on its native OS, in an isolated folder."""
import argparse
import json
import os
from pathlib import Path
import re
import socket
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
        env = dict(os.environ, HOMESTORE_DSN="file:smoke.sqlite?_pragma=foreign_keys(1)&_pragma=busy_timeout(5000)")
        # Only the executable is needed; no source tree, PHP, npm or DB server.
        subprocess.run([str(binary), "-db", "sqlite", "-bootstrap-user", "-name", "Smoke User", "-email", "smoke@example.test"], input="smoke-password\n", text=True, cwd=root, env=env, check=True, timeout=30)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        def request(path, data=None, token=None):
            headers = {"Accept":"application/json"} if path.startswith("/api/") else {}
            if data is not None:
                headers["Content-Type"] = "application/json"
            if token:
                headers["Authorization"] = "Bearer " + token
            req = urllib.request.Request(origin + path, data=json.dumps(data).encode() if data is not None else None, headers=headers)
            with opener.open(req, timeout=5) as response:
                return response.read(), response.headers
        log = root / "server.log"
        with log.open("wb") as stream:
            proc = subprocess.Popen([str(binary), "-db", "sqlite", "-listen", f"127.0.0.1:{port}"], cwd=root, env=env, stdout=stream, stderr=subprocess.STDOUT)
            try:
                for _ in range(60):
                    if proc.poll() is not None:
                        raise RuntimeError(f"server exited: {proc.returncode}")
                    try:
                        health, _ = request("/api/health")
                        break
                    except OSError:
                        time.sleep(.25)
                else:
                    raise RuntimeError("health endpoint did not become ready")
                assert json.loads(health)["status"] == "ok"
                html, headers = request("/")
                assert "text/html" in headers.get("Content-Type","")
                asset = re.search(rb'(?:src|href)="(/_nuxt/[^"]+\.(?:js|css))"', html)
                assert asset, "compiled frontend asset missing"
                body, _ = request(asset.group(1).decode())
                assert body, "compiled frontend asset empty"
                deep, headers = request("/item/123")
                assert deep and "text/html" in headers.get("Content-Type","")
                result, _ = request("/api/login", {"email":"smoke@example.test","password":"smoke-password"})
                token = json.loads(result)["token"]
                assert re.fullmatch(r"[a-f0-9]{128}", token)
                for path in ("/api/unit/all", "/api/warehouse/all", "/api/category/all", "/api/vendor/all"):
                    data, _ = request(path, token=token)
                    assert json.loads(data)["data"] == [], path
                svg = b'<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10" fill="red"/></svg>'
                boundary = "HomeStoreSmokeBoundary"
                upload = (f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="red.svg"\r\nContent-Type: image/svg+xml\r\n\r\n'.encode() + svg + f'\r\n--{boundary}--\r\n'.encode())
                req = urllib.request.Request(origin + "/api/image", data=upload, headers={"Authorization":"Bearer "+token, "Content-Type":"multipart/form-data; boundary="+boundary, "Accept":"application/json"})
                with opener.open(req, timeout=15) as response:
                    assert response.status == 201
                    image = json.load(response)["data"]
                for path in (image["url"], "/api/image/48x48_cover/" + image["sha256"]):
                    body, headers = request(path)
                    assert body == svg and headers.get("Content-Type") == "image/svg+xml", path
                    assert headers.get("X-Content-Type-Options") == "nosniff"
                pdf, headers = request("/api/label/generate", {"labels":[{"code":"018f0000-0000-7000-8000-000000000001","title":"Гайка М8"}]}, token=token)
                assert pdf.startswith(b"%PDF-") and b"%%EOF" in pdf and headers.get("Content-Type") == "application/pdf"
                print("Native binary smoke test passed")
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
