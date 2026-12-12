#!/usr/bin/env python3
"""Exercise the actual private IPv4 listener in both user modes on an isolated DB."""
import argparse
import ipaddress
import json
from pathlib import Path
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

PRIVATE = tuple(ipaddress.ip_network(n) for n in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"))


def private_address():
    candidates = []
    # UDP connect chooses a local route; it does not transmit a datagram.
    try:
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.connect(("192.0.2.1", 9))
            candidates.append(sock.getsockname()[0])
    except OSError:
        pass
    try:
        candidates.extend(r[4][0] for r in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET))
    except OSError:
        pass
    for candidate in dict.fromkeys(candidates):
        if any(ipaddress.ip_address(candidate) in net for net in PRIVATE):
            try:
                with socket.socket() as sock:
                    sock.bind((candidate, 0))
                return candidate
            except OSError:
                continue
    return None


def run(binary, frontend, ip, single, wildcard=False):
    with tempfile.TemporaryDirectory(prefix="homestore-lan-") as tmp:
        root = Path(tmp)
        config = root / "config.json"
        with socket.socket() as local, socket.socket() as remote:
            local.bind(("127.0.0.1", 0))
            port = local.getsockname()[1]
            remote.bind((ip, port))
        loopback = f"http://127.0.0.1:{port}"
        lan = f"http://{ip}:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        credentials = dict(email="lan-test@example.test", password="lan-test-password")
        token = None
        proc = None

        def request(origin, path, body=None, method=None, auth=False, extra=None):
            headers = {"Content-Type": "application/json"}
            if auth and token:
                headers["Authorization"] = "Bearer " + token
            headers.update(extra or {})
            req = urllib.request.Request(origin + "/api/" + path,
                         data=json.dumps(body).encode() if body is not None else None,
                         method=method, headers=headers)
            with opener.open(req, timeout=5) as response:
                return json.load(response)

        def reject(status, origin, path, **kwargs):
            try:
                request(origin, path, **kwargs)
            except urllib.error.HTTPError as error:
                assert error.code == status, (path, error.code, error.read())
            else:
                raise AssertionError(f"Expected HTTP {status} for {path}")

        def disconnected():
            try:
                request(lan, "health")
            except urllib.error.HTTPError as error:
                raise AssertionError(f"LAN is still listening: HTTP {error.code}")
            except OSError:
                return
            raise AssertionError("LAN is still listening")

        def ready(origin, path):
            for _ in range(160):
                if proc.poll() is not None:
                    raise RuntimeError(f"Server exited: {proc.returncode}")
                try:
                    return request(origin, path)
                except OSError:
                    time.sleep(.25)
            raise RuntimeError(f"Server did not start at {origin}")

        def stop():
            nonlocal proc
            if proc is not None and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()
            proc = None

        log = root / "server.log"
        with log.open("wb") as stream:
            def start():
                return subprocess.Popen([str(binary), "--config", str(config), "--port", str(port),
                                         "--frontend", str(frontend), "--console"],
                                        cwd=root, stdout=stream, stderr=subprocess.STDOUT)
            try:
                proc = start()
                assert ready(loopback, "setup")["required"]
                disconnected()  # first-run wizard must be local-only
                choices = request(loopback, "setup/addresses")
                assert choices[-1] == "0.0.0.0" and ip in choices, choices
                body = dict(locale="en", single_user_mode=single, database="sqlite",
                            storage="local", lan_ip="0.0.0.0" if wildcard else ip)
                if not single:
                    body["admin"] = dict(name="LAN test", **credentials)
                assert request(loopback, "setup", body)["ok"]
                assert ready(lan, "health")["status"] == "ok"
                assert request(loopback, "health")["status"] == "ok"
                assert request(lan, "system/session")["single_user_mode"] is single
                if not single:
                    reject(401, lan, "item")
                    reject(401, loopback, "item")
                    token = request(lan, "login", credentials)["token"]
                reject(403, lan, "item", auth=True, extra={"Host": f"evil.invalid:{port}"})
                reject(403, lan, "item", auth=True, body={"title": "Rejected"},
                       extra={"Origin": "http://evil.invalid"})
                created = request(lan, "item", {"title": "LAN smoke item", "quantity": 3},
                                  auth=True, extra={"Origin": lan})
                iid = created["data"]["payload"]["id"]
                assert request(loopback, f"item/{iid}", auth=True)["data"]["payload"]["quantity"] == 3
                settings = request(lan, "system/settings", auth=True)
                if wildcard:
                    assert {loopback + "/", lan + "/"} <= set(settings["active_urls"])
                    assert settings["config"]["lan_ip"] == "0.0.0.0"
                    assert settings["network_addresses"][-1] == "0.0.0.0"
                else:
                    assert set(settings["active_urls"]) == {loopback + "/", lan + "/"}
                assert settings["config"]["single_user_mode"] is single
                response = request(lan, "system/settings", {"lan_ip": None}, "PUT", auth=True)
                assert response["restart_required"]
                stop()
                proc = start()
                assert ready(loopback, "health")["status"] == "ok"
                disconnected()
                assert request(loopback, "system/session")["single_user_mode"] is single
                if not single:
                    token = request(loopback, "login", credentials)["token"]
                assert request(loopback, f"item/{iid}", auth=True)["data"]["payload"]["quantity"] == 3
                print(f"LAN smoke passed ({'single-user without login' if single else 'multi-user with login'}).", flush=True)
            finally:
                stop()
                print(log.read_text(encoding="utf-8", errors="replace"))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--frontend", type=Path)
    parser.add_argument("--require-private-ip", action="store_true")
    args = parser.parse_args()
    binary = args.binary.resolve()
    frontend = (args.frontend or binary.parent / "data/frontend").resolve()
    assert (frontend / "index.html").is_file(), frontend
    ip = private_address()
    if not ip:
        if args.require_private_ip:
            raise RuntimeError("No bindable RFC1918 IPv4 interface")
        print("LAN smoke skipped: no bindable RFC1918 IPv4 interface.")
    else:
        for single in (True, False):
            run(binary, frontend, ip, single)
            run(binary, frontend, ip, single, wildcard=True)
