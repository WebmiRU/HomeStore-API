#!/usr/bin/env python3
"""Exercise real program replacement using a CI-local 0.x tag, never push it."""
import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile

from release_version import ROOT, TAG, git, require_binary_identity, resolve_version

spec = importlib.util.spec_from_file_location("package_release", ROOT / "scripts/package-release.py")
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


def candidate(old, output):
    old_version, commit = resolve_version()
    require_binary_identity(old, old_version, commit)
    if not old_version.startswith("0.0.0-dev+"):
        raise RuntimeError("The isolated upgrade smoke requires an untagged commit")
    tags = set(git("tag", "--list").splitlines())
    version = next("0.9." + str(n) for n in range(9999, 1009999)
                   if "v0.9." + str(n) not in tags)
    tag = "v" + version
    subprocess.run(["git", "tag", tag, commit], cwd=ROOT, check=True)
    try:
        # Force the build script to recheck the tag, even on filesystems
        # where directory modification times are coarse.
        os.utime(ROOT / "build.rs", None)
        command = ["cargo", "+stable", "build", "--locked", "--release"]
        if os.name == "nt":
            command += ["--features", "desktop"]
        subprocess.run(command, cwd=ROOT, check=True, timeout=600)
        binary = ROOT / "target/release" / ("homestore-rust.exe" if os.name == "nt" else "homestore-rust")
        require_binary_identity(binary, version, commit)
        good = release.archive(binary, old.parent / "data/frontend",
                               old.parent / "data/fonts", output / "good", version, commit)
        # Valid ZIP and hashes but an intentionally wrong compiled version:
        # must force rollback after the backup, before opening the database.
        bad = release.archive(old, old.parent / "data/frontend",
                              old.parent / "data/fonts", output / "bad", version, commit)
        return old_version, version, good, bad
    finally:
        subprocess.run(["git", "tag", "-d", tag], cwd=ROOT, check=True)
        os.utime(ROOT / "build.rs", None)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def run(binary):
    with tempfile.TemporaryDirectory(prefix="homestore-update-smoke-") as tmp:
        root = Path(tmp)
        old_version, version, good, bad = candidate(binary, root / "packages")
        install = root / "HomeStore тест update"
        install.mkdir()
        executable = install / binary.name
        shutil.copy2(binary, executable)
        for directory in ("frontend", "fonts"):
            shutil.copytree(binary.parent / "data" / directory, install / "data" / directory)
        controller = root / ("controller.exe" if os.name == "nt" else "controller")
        shutil.copy2(binary, controller)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        proc = None
        log = root / "server.log"

        def request(path, data=None):
            body = json.dumps(data).encode() if data is not None else None
            req = urllib.request.Request(origin + path, data=body,
                                         headers={"Content-Type": "application/json"})
            with opener.open(req, timeout=5) as res:
                return json.loads(res.read())

        def stop():
            nonlocal proc
            if proc is None:
                return
            if proc.poll() is None:
                if os.name == "nt":
                    subprocess.run([str(executable), "--quit", "--config",
                                    str(install / "config.json")],
                                   cwd=install, check=True, timeout=40)
                else:
                    proc.send_signal(signal.SIGINT)
                proc.wait(timeout=40)
            assert proc.returncode == 0, proc.returncode
            proc = None

        def start(expected, setup=False):
            nonlocal proc
            with log.open("ab") as out:
                proc = subprocess.Popen([str(executable), "--console", "--port", str(port)],
                                        cwd=root, stdout=out, stderr=subprocess.STDOUT)
            deadline = time.monotonic() + 45
            while time.monotonic() < deadline:
                if proc.poll() is not None:
                    raise RuntimeError(f"Server exited: {proc.returncode}")
                try:
                    if setup and not (install / "config.json").exists():
                        if request("/api/setup")["required"]:
                            request("/api/setup", {"locale": "ru", "single_user_mode": True,
                                                   "database": "sqlite", "storage": "local"})
                    health = request("/api/health")
                    if health["status"] == "ok":
                        assert health["version"] == expected, health
                        return
                except (OSError, urllib.error.HTTPError, KeyError):
                    time.sleep(.25)
            raise RuntimeError("Server did not start")

        def apply(archive, expected_ok, sha=None):
            command = [str(controller), "--apply-update", str(install),
                       "--update-archive", str(archive), "--update-version", version,
                       "--update-sha256", sha or digest(archive)]
            result = subprocess.run(command, cwd=root, timeout=180, capture_output=True)
            print(result.stdout.decode("utf-8", errors="replace"), flush=True)
            print(result.stderr.decode("utf-8", errors="replace"), flush=True)
            assert (result.returncode == 0) == expected_ok, result.returncode

        try:
            start(old_version, setup=True)
            item = request("/api/item", {"title": "Update fixture", "quantity": 3,
                                         "codes": ["0123456789012"]})
            item_id = item["data"]["payload"]["id"]
            locale = install / "data/locales/ru.json"
            locale.parent.mkdir(exist_ok=True)
            locale.write_text('{"setup.title":"Custom user locale"}', encoding="utf-8")
            (install / "data/files").mkdir(exist_ok=True)
            private = install / "data/files/private-marker.txt"
            private.write_text("unchanged", encoding="utf-8")
            # Refuse to replace an installation while its process is alive.
            apply(good, False)
            assert not list((install / "data/backups").glob("*.zip"))
            stop()
            protected = [install / "config.json", install / "data/database.sqlite", locale, private]
            before = {p: digest(p) for p in protected}
            old_hash = digest(executable)
            apply(good, False, "0" * 64)
            assert digest(executable) == old_hash
            assert not list((install / "data/backups").glob("*.zip"))
            apply(bad, False)
            assert digest(executable) == old_hash
            assert {p: digest(p) for p in protected} == before
            assert not (install / ".homestore-update-pending").exists()
            assert list(install.glob(".homestore-update-recovered-*"))
            assert list((install / "data/backups").glob("*.zip"))
            apply(good, True)
            assert digest(executable) != old_hash
            assert {p: digest(p) for p in protected} == before
            assert not (install / ".homestore-update-pending").exists()
            retained = list(install.glob(".homestore-update-installed-*"))
            assert len(retained) == 1
            assert digest(retained[0] / "old" / executable.name) == old_hash
            journal = json.loads((retained[0] / "journal.json").read_text(encoding="utf-8"))
            assert journal["version"] == version
            backup = install / "data/backups" / journal["backup"]["name"]
            assert backup.is_file()
            with zipfile.ZipFile(backup) as z:
                assert z.testzip() is None
                manifest = json.loads(z.read("manifest.json"))
                assert manifest["format"] == "homestore-backup-v1"
            start(version)
            payload = request("/api/code/search?q=0123456789012")["data"]["payload"]
            assert payload["id"] == item_id
            assert request("/api/item/" + str(item_id))["data"]
            assert locale.read_text(encoding="utf-8") == '{"setup.title":"Custom user locale"}'
            stop()
            print("Real update smoke passed: live lock, invalid SHA, backup, rollback, version identity, restart and preserved inventory.", flush=True)
        finally:
            if proc is not None and proc.poll() is None:
                proc.kill()
                proc.wait()
            if log.is_file():
                print(log.read_text(encoding="utf-8", errors="replace"), flush=True)


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="backslashreplace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    run(parser.parse_args().binary.resolve())
