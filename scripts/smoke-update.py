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
        subprocess.run(command, cwd=ROOT, env=dict(os.environ, HOMESTORE_DISTRIBUTION="windows" if os.name == "nt" else "portable"), check=True, timeout=600)
        binary = ROOT / "target/release" / ("homestore-rust.exe" if os.name == "nt" else "homestore-rust")
        schema = require_binary_identity(binary, version, commit)
        good = release.archive(binary, old.parent / "data/frontend",
                               old.parent / "data/fonts", output / "good", version, commit, schema=schema)
        # Valid ZIP and hashes but an intentionally wrong compiled version:
        # must force rollback after the backup, before opening the database.
        bad = release.archive(old, old.parent / "data/frontend",
                              old.parent / "data/fonts", output / "bad", version, commit, schema=schema)
        return old_version, version, good, bad
    finally:
        subprocess.run(["git", "tag", "-d", tag], cwd=ROOT, check=True)
        os.utime(ROOT / "build.rs", None)


def digest(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def run(binary, skip_backup=False):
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
        handoff_proc = None
        restarted_pid = None
        log = root / "server.log"

        def request(path, data=None, method=None):
            body = json.dumps(data).encode() if data is not None else None
            req = urllib.request.Request(origin + path, data=body, method=method,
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
            # Keep config byte-for-byte stable during this offline-update smoke.
            # Daily-check persistence and sidecar migration have their own tests.
            prefs=request("/api/system/update/preferences", {"enabled": False, "interval_days": 1}, method="PUT")
            assert prefs["enabled"] is False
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
            # Simulate the config of 0.9.3 (settings in a sidecar), then
            # verify the migration on a real startup before testing handoff.
            config_path = install / "config.json"
            original = json.loads(config_path.read_text(encoding="utf-8"))
            legacy = original.pop("updates")
            legacy.update({"enabled": False, "interval_days": 7,
                           "last_attempt": "2026-12-14", "last_notice": "2026-12-14",
                           "latest": "0.9.3"})
            sidecar = config_path.with_suffix(".update-check.json")
            config_path.write_text(json.dumps(original), encoding="utf-8")
            sidecar.write_text(json.dumps(legacy), encoding="utf-8")
            start(old_version)
            migrated = json.loads(config_path.read_text(encoding="utf-8"))
            assert not sidecar.exists()
            assert migrated.pop("updates") == legacy
            assert migrated == original
            assert request("/api/system/update/preferences")["enabled"] is False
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
            # Start the old server once more; a separate controller must wait
            # for its installation lock before making a full backup and restart.
            start(old_version)
            # Create an ordinary valid archive in the live old application,
            # then pass a confirmed preparation receipt to the real controller.
            # The UI-level write lease is tested separately in Rust.
            def fingerprint():
                db = install / "data/database.sqlite"
                cfg = install / "config.json"
                assert not Path(str(db) + "-journal").exists()
                parts = [cfg, db]
                wal = Path(str(db) + "-wal")
                if wal.exists() and wal.stat().st_size:
                    parts.append(wal)
                result = hashlib.sha256()
                for path in parts:
                    result.update(path.stat().st_size.to_bytes(8, "little"))
                    result.update(digest(path).encode("ascii"))
                return result.hexdigest()

            source = fingerprint()
            selection = None
            if not skip_backup:
                job = request("/api/system/backups/jobs", {"include_images": True,
                    "include_config": True, "include_db_credentials": False, "include_s3_credentials": False})
                deadline = time.monotonic() + 60
                while time.monotonic() < deadline:
                    job = next(j for j in request("/api/system/backups/jobs") if j["id"] == job["id"])
                    if job["status"] not in ("queued", "running", "cancelling"):
                        break
                    time.sleep(.2)
                assert job["status"] == "completed", job
                assert fingerprint() == source, "Source changed while creating the archive"
                preview = install / "data/backups" / job["name"]
                assert preview.is_file()
                receipt = job["receipt"]
                receipt.update({"source_fingerprint": source, "sha256": digest(preview)})
                selection = {"context": {"version": version, "location": {
                    "type": "local", "path": "data/backups", "s3_id": ""}},
                    "receipt": receipt, "include_images": True, "include_config": True,
                    "name": job["name"]}
            backup_count = len(list((install / "data/backups").glob("*.zip")))
            status = install / ".homestore-update-status.json"
            request_file = root / "handoff.json"
            request_file.write_text(json.dumps({
                "root": str(install), "archive": str(good), "sha256": digest(good),
                "version": version, "config_sha256": digest(install / "config.json"),
                "port": port, "mode": "console", "log": ".homestore-update-smoke.log",
                "selection": selection, "skip_backup": skip_backup, "requires_images": skip_backup,
            }), encoding="utf-8")
            if os.name != "nt":
                # A supervised process must refuse handoff even if it is
                # otherwise an eligible, user-owned portable distribution.
                blocked = subprocess.run([str(controller), "--update-handoff", str(request_file)],
                    cwd=root, env=dict(os.environ, INVOCATION_ID="smoke-supervised"),
                    capture_output=True, timeout=15)
                diagnostic = (blocked.stdout + blocked.stderr).decode("utf-8", errors="replace")
                assert blocked.returncode != 0 and "(service)" in diagnostic, diagnostic
                assert digest(executable) == old_hash
                assert not status.exists()
            with (root / "controller.log").open("wb") as out:
                handoff_proc = subprocess.Popen([str(controller), "--update-handoff", str(request_file)],
                                               cwd=root, stdout=out, stderr=subprocess.STDOUT)
            time.sleep(.5)
            assert handoff_proc.poll() is None, (root / "controller.log").read_text(encoding="utf-8", errors="replace")
            assert digest(executable) == old_hash
            stop()
            unchanged = fingerprint() == source
            handoff_proc.wait(timeout=240)
            if handoff_proc.returncode != 0:
                raise RuntimeError((root / "controller.log").read_text(encoding="utf-8", errors="replace"))
            info = json.loads(status.read_text(encoding="utf-8"))
            assert info["status"] == "complete", info
            restarted_pid = info["server_pid"]
            assert request("/api/health")["version"] == version
            assert digest(executable) != old_hash
            # The real startup may run SQLite housekeeping, but user config,
            # locale and image bytes remain unchanged and inventory is checked.
            assert all(digest(p) == before[p] for p in protected if p.name != "database.sqlite")
            assert not (install / ".homestore-update-pending").exists()
            retained = list(install.glob(".homestore-update-installed-*"))
            assert len(retained) == 1
            assert digest(retained[0] / "old" / executable.name) == old_hash
            journal = json.loads((retained[0] / "journal.json").read_text(encoding="utf-8"))
            assert journal["version"] == version
            if skip_backup:
                assert journal["backup"] == {"skipped": True, "reason": "user_confirmed"}, journal
                assert len(list((install / "data/backups").glob("*.zip"))) == backup_count
            else:
                if unchanged:
                    assert journal["backup"]["reused"] is True, journal
                    assert len(list((install / "data/backups").glob("*.zip"))) == backup_count
                else:
                    assert journal["backup"]["reused"] is False, journal
                backup = install / "data/backups" / journal["backup"]["name"]
                assert backup.is_file()
                with zipfile.ZipFile(backup) as z:
                    assert z.testzip() is None
                    manifest = json.loads(z.read("manifest.json"))
                    assert manifest["format"] == "homestore-backup-v1"
            payload = request("/api/code/search?q=0123456789012")["data"]["payload"]
            assert payload["id"] == item_id
            assert request("/api/item/" + str(item_id))["data"]
            assert locale.read_text(encoding="utf-8") == '{"setup.title":"Custom user locale"}'
            print(f"Real update smoke passed (skip_backup={skip_backup}): live lock, invalid SHA, backup decision, rollback, external handoff, automatic restart and preserved inventory.", flush=True)
        finally:
            if handoff_proc is not None and handoff_proc.poll() is None:
                handoff_proc.kill()
                handoff_proc.wait()
            if restarted_pid is not None:
                if os.name == "nt":
                    subprocess.run([str(executable), "--quit", "--config", str(install / "config.json")],
                                   cwd=install, check=True, timeout=40)
                else:
                    try:
                        if Path("/proc", str(restarted_pid), "exe").resolve() == executable.resolve():
                            os.kill(restarted_pid, signal.SIGINT)
                    except ProcessLookupError:
                        pass
                    deadline = time.monotonic() + 30
                    while time.monotonic() < deadline:
                        try:
                            request("/api/health")
                        except OSError:
                            break
                        time.sleep(.25)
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
    parser.add_argument("--skip-backup", action="store_true", help="Exercise explicit refusal, including a sensitive update")
    args = parser.parse_args()
    run(args.binary.resolve(), args.skip_backup)
