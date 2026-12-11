#!/usr/bin/env python3
"""Measure a disposable, freshly initialized Rust/SQLite installation.

No real databases, external services or Go binary. Raw observations are JSON;
backup/restore failures remain visible even when HTTP read/write tests pass.
"""
import argparse
import concurrent.futures
import json
import math
import os
from pathlib import Path
import random
import shutil
import socket
import sqlite3
import statistics
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request


def code(i):
    return f"{i:013d}"


def rss(pid):
    if os.name == "posix" and Path(f"/proc/{pid}/status").exists():
        fields = {}
        for line in Path(f"/proc/{pid}/status").read_text().splitlines():
            if line.startswith(("VmRSS:", "VmHWM:")):
                k, v = line.split(":", 1)
                fields[k] = int(v.split()[0]) * 1024
        return fields.get("VmRSS"), fields.get("VmHWM")
    if os.name == "nt":
        import ctypes
        from ctypes import wintypes
        class Memory(ctypes.Structure):
            _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [
                (name, ctypes.c_size_t) for name in (
                    "PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage",
                    "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage",
                    "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage")]
        k = ctypes.WinDLL("kernel32", use_last_error=True)
        k.OpenProcess.restype = wintypes.HANDLE
        k.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        k.CloseHandle.argtypes = [wintypes.HANDLE]
        p = k.OpenProcess(0x410, False, pid)
        if p:
            try:
                info = Memory()
                info.cb = ctypes.sizeof(info)
                get = ctypes.WinDLL("psapi").GetProcessMemoryInfo
                get.argtypes = [wintypes.HANDLE, ctypes.POINTER(Memory), wintypes.DWORD]
                if get(p, ctypes.byref(info), info.cb):
                    return info.WorkingSetSize, info.PeakWorkingSetSize
            finally:
                k.CloseHandle(p)
    return None, None


def seed(path, cards, movements):
    stamp = "2026-01-01 00:00:00"
    with sqlite3.connect(path) as db:
        db.execute("PRAGMA foreign_keys=ON")
        db.execute("INSERT INTO warehouse(id,user_id,title) VALUES(1,1,'Benchmark warehouse')")
        db.executemany("INSERT INTO store(id,user_id,warehouse_id,warehouse_root_id,title) VALUES(?,1,1,1,?)",
                       ((i, f"Shelf {i}") for i in range(1, 21)))
        db.executemany("INSERT INTO item(id,user_id,title,quantity,store_id,created_at,updated_at) VALUES(?,1,?,100,?,?,?)",
                       ((i, f"SKU{i:09d}", 1 + i % 20, stamp, stamp) for i in range(1, cards + 1)))
        db.executemany("INSERT INTO code(code,item_id,user_id,sort) VALUES(?,?,1,0)",
                       ((code(i), i) for i in range(1, cards + 1)))
        # A million line-items need not imply a million operation headers.
        batch = 100
        db.executemany("INSERT INTO stock_operation(id,user_id,direction,created_at,updated_at) VALUES(?,1,'replenish',?,?)",
                       ((i, stamp, stamp) for i in range(1, (movements + batch - 1) // batch + 1)))
        db.executemany("INSERT INTO stock_operation_item(operation_id,item_id,owner_id,item_title,quantity,before,after,created_at,updated_at) VALUES(?,?,1,?,1,99,100,?,?)",
                       ((1 + i // batch, 1 + i % cards, f"SKU{1 + i % cards:09d}", stamp, stamp) for i in range(movements)))
        assert db.execute("PRAGMA foreign_key_check").fetchone() is None


def run(binary, cards, movements, count, workers):
    with tempfile.TemporaryDirectory(prefix="homestore-load-") as tmp:
        root = Path(tmp)
        executable = root / binary.name
        shutil.copy2(binary, executable)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        origin = f"http://127.0.0.1:{port}"
        log = root / "server.log"
        def request(path, data=None, method=None, timeout=120, content_type="application/json"):
            if data is not None and not isinstance(data, bytes):
                data = json.dumps(data).encode()
            req = urllib.request.Request(origin + path, data=data, method=method,
                                         headers={"Content-Type": content_type})
            with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(req, timeout=timeout) as response:
                return response.read()
        def js(path, data=None, method=None, timeout=120):
            return json.loads(request(path, data, method, timeout))
        with log.open("wb") as stream:
            def start():
                p = subprocess.Popen([str(executable), "--port", str(port), "--console"],
                                     cwd=root, stdout=stream, stderr=subprocess.STDOUT)
                for _ in range(160):
                    if p.poll() is not None:
                        raise RuntimeError(log.read_text(errors="replace"))
                    try:
                        if not (root / "config.json").exists():
                            try:
                                if js("/api/setup", timeout=1)["required"]:
                                    js("/api/setup", {"locale":"ru","single_user_mode":True,"database":"sqlite","storage":"local"}, "POST")
                            except urllib.error.HTTPError as e:
                                if e.code not in (404,503): raise
                        if js("/api/health", timeout=1)["status"] == "ok":
                            return p
                    except OSError:
                        time.sleep(.25)
                p.kill()
                p.wait()
                raise RuntimeError("Server startup timeout")
            def stop(p):
                if p.poll() is None:
                    p.terminate()
                    try:
                        p.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        p.kill()
                        p.wait()
            proc = start()
            stop(proc)
            db = root / "data" / "database.sqlite"
            seed(db, cards, movements)
            proc = start()
            report = {"cards": cards, "movement_rows": movements, "database_bytes": db.stat().st_size,
                      "binary_bytes": binary.stat().st_size, "initial_rss_bytes": rss(proc.pid)[0], "cases": []}
            rng = random.Random(2026)
            def scan(i):
                assert js("/api/code/search?q=" + code(i))["data"]["payload"]["id"] == i
            def search(i):
                data = js("/api/search?" + urllib.parse.urlencode({"q": f"SKU{i:09d}"}))["data"]
                assert any(x["payload"]["id"] == i for x in data)
            def listing(i):
                result = js(f"/api/item?page={1+(i-1)//20}&per_page=20")
                assert result["meta"]["total"] == cards and result["data"]
            def operation(i):
                result = js("/api/operation", {"type": "operation.replenish", "payload": [
                    {"item_id": i, "code": code(i), "quantity": 1}]})
                assert result["operation"]["id"]
            def journal(i):
                result = js(f"/api/item/{i}/movements")
                assert isinstance(result["data"], list)
            def measure(label, function, concurrency):
                ids = [rng.randint(1, cards) for _ in range(count)]
                for i in ids[:3]:
                    function(i)
                def one(i):
                    started = time.perf_counter()
                    function(i)
                    return (time.perf_counter() - started) * 1000
                started = time.perf_counter()
                with concurrent.futures.ThreadPoolExecutor(max_workers=concurrency) as pool:
                    values = sorted(pool.map(one, ids))
                elapsed = time.perf_counter() - started
                row = {"case": label, "clients": concurrency, "requests": count,
                       "p50_ms": statistics.median(values), "p95_ms": values[math.ceil(.95*count)-1],
                       "p99_ms": values[math.ceil(.99*count)-1], "max_ms": values[-1],
                       "requests_per_second": count/elapsed, "rss_bytes": rss(proc.pid)[0],
                       "peak_rss_bytes": rss(proc.pid)[1]}
                report["cases"].append(row)
                print(json.dumps({"cards": cards, **row}), flush=True)
            try:
                for concurrency in workers:
                    for label, fn in (("scan", scan), ("search_exact", search), ("list", listing),
                                      ("journal", journal), ("replenish", operation)):
                        measure(label, fn, concurrency)
                # Backup failures are recorded, not silently reported as success.
                # Preserve the same seeded database and verify restoration with a changed title.
                opts = {"include_images": False, "include_config": True,
                        "include_db_credentials": False, "include_s3_credentials": False}
                started = time.perf_counter()
                try:
                    task = js("/api/system/backups/jobs", opts)
                    deadline = time.monotonic() + 300
                    while time.monotonic() < deadline:
                        task = next(x for x in js("/api/system/backups/jobs") if x["id"] == task["id"])
                        if task["status"] in ("completed", "failed", "cancelled", "interrupted"):
                            break
                        time.sleep(.25)
                    report["backup"] = {"status": task["status"], "seconds": time.perf_counter()-started,
                                        "error": task.get("error")}
                    if task["status"] == "completed":
                        archive = root / "data" / "backups" / task["name"]
                        if not archive.exists():
                            matches = list(root.rglob(task["name"]))
                            assert len(matches) == 1
                            archive = matches[0]
                        report["backup"]["bytes"] = archive.stat().st_size
                        js("/api/item/1", {"title": "Changed benchmark"}, "PUT")
                        started = time.perf_counter()
                        result = json.loads(request(
                                        "/api/system/backups/restore?confirm=replace", archive.read_bytes(),
                                        "POST", 300, "application/zip"))
                        assert result["data_restored"]
                        assert js("/api/item/1")["data"]["payload"]["title"] == "SKU000000001"
                        assert js("/api/item?per_page=1")["meta"]["total"] == cards
                        report["restore"] = {"status": "completed", "seconds": time.perf_counter()-started}
                except (OSError, ValueError, AssertionError, StopIteration) as exc:
                    report["backup_or_restore_error"] = str(exc) or type(exc).__name__
                report["final_rss_bytes"], report["peak_rss_bytes"] = rss(proc.pid)
                print(json.dumps({"cards": cards, "backup": report.get("backup"),
                                  "restore": report.get("restore"), "error": report.get("backup_or_restore_error")}), flush=True)
                return report
            finally:
                stop(proc)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("binary", type=Path)
    p.add_argument("--cards", nargs="+", type=int, default=[1000, 10000, 100000])
    p.add_argument("--movements", type=int, default=1000000, help="movement rows for largest dataset")
    p.add_argument("--requests", type=int, default=50)
    p.add_argument("--workers", nargs="+", type=int, default=[1, 5, 10])
    p.add_argument("--output", type=Path, default=Path("load-report.json"))
    args = p.parse_args()
    assert min(args.cards) > 0 and args.movements >= 0 and args.requests > 0 and min(args.workers) > 0
    reports = []
    for cards in args.cards:
        report = run(args.binary.resolve(), cards, args.movements if cards == max(args.cards) else cards*10,
                     args.requests, args.workers)
        reports.append(report)
        args.output.write_text(json.dumps(reports, indent=2, ensure_ascii=False), encoding="utf-8")
    if any(r.get("backup", {}).get("status") != "completed" or r.get("restore", {}).get("status") != "completed" for r in reports):
        raise SystemExit("Load test backup/restore failed; see report")


if __name__ == "__main__":
    main()
