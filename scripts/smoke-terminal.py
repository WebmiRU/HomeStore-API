#!/usr/bin/env python3
"""Exercise the actual Terminal via a Linux PTY against a throwaway SQLite HomeStore."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import socket
import struct
import subprocess
import tempfile
import termios
import time
import urllib.request

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("terminal", type=Path)
    parser.add_argument("--frontend", type=Path, default=Path("frontend/.output/public"))
    args = parser.parse_args()
    server, terminal, frontend = (p.resolve() for p in (args.server,args.terminal,args.frontend))
    with tempfile.TemporaryDirectory(prefix="homestore-terminal-smoke-") as tmp:
        root = Path(tmp)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            port=sock.getsockname()[1]
        origin=f"http://127.0.0.1:{port}"
        opener=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        def api(path, body=None, method=None):
            req=urllib.request.Request(origin+"/api/"+path, data=json.dumps(body).encode() if body is not None else None, method=method, headers={"Content-Type":"application/json"})
            with opener.open(req,timeout=4) as result:
                return json.load(result)
        with (root/"server.log").open("wb") as log:
            proc=subprocess.Popen([str(server),"--config",str(root/"config.json"),"--port",str(port),"--frontend",str(frontend),"--console"],cwd=root,stdout=log,stderr=subprocess.STDOUT)
            client=None
            fd=None
            try:
                for _ in range(100):
                    try:
                        if api("setup")["required"]: break
                    except OSError: time.sleep(.15)
                else: raise AssertionError("Server setup not reachable")
                assert api("setup",dict(locale="ru",single_user_mode=True,database="sqlite",storage="local"))["ok"]
                code="0123456789012"
                item=api("item",dict(title="Terminal smoke fixture",quantity=10,codes=[code]))["data"]["payload"]["id"]
                second_code="01a29a70-d802-77fb-b33a-6cbe4bc6fd1c"
                second=api("item",dict(title="Screws smoke fixture",quantity=150,codes=[second_code]))["data"]["payload"]["id"]
                def stock(id=item):
                    return api(f"item/{id}")["data"]["payload"]["quantity"]
                assert stock()==10
                fd, slave=pty.openpty()
                fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack("HHHH",35,140,0,0))
                client=subprocess.Popen([str(terminal),"--server",origin,"--config-dir",str(root/"terminal")],stdin=slave,stdout=slave,stderr=slave,cwd=root,env={**os.environ,"TERM":"xterm-256color"})
                os.close(slave)
                transcript=bytearray()
                def drain(seconds=.25):
                    end=time.monotonic()+seconds
                    while time.monotonic()<end:
                        if select.select([fd],[],[],.05)[0]:
                            try: transcript.extend(os.read(fd,65536))
                            except OSError: break
                def key(data):
                    os.write(fd,data);drain()
                def wait_stock(want):
                    for _ in range(40):
                        drain(.1)
                        if stock()==want:return
                    raise AssertionError(f"Expected {want}, actual {stock()}: {transcript[-3000:]!r}")
                drain(1)
                # Navigate the section menu using real arrow keys (no F3).
                key(b"\x1b[B");key(b"\x1b[B");key(b"\x1b[A");key(b"\x1b[B")
                key(b"\r");assert stock()==10
                # Scan in write-off, then explicit Enter. The scan alone must not write.
                key(code.encode()+b"\r");assert stock()==10
                key(b"\r");wait_stock(9)
                # F2 replenish, enable fast mode with F6, scan once.
                key(b"\x1bOQ");key(b"\x1b[17~");key(code.encode()+b"\r");wait_stock(10)
                # A non-existent code does not change stock.
                key(b"0000000000000\r");assert stock()==10
                assert not (root/"terminal"/"pending.json").exists()
                # Search page: multiple scans, repeat count, Russian layout,
                # explicit quantity edit, then one batch request.
                key(b"\x1bOP")  # F1 search, disable fast mode
                key(code.encode()+b"\r")
                key(b"\x1b[18~")  # Even with quantity edit open, a full scan is a code.
                key("01ф29ф70-в802-77аи-и33ф-6сиу4ис6ав1с\r".encode())
                key(code.encode()+b"\r")
                key(b"\x1b[B")  # Select screws, not the last scanned first item
                key(b"\x1b[18~") # F7 quantity edit
                key(b"\x7f100\r")
                assert stock()==10 and stock(second)==150, "Scan or quantity unexpectedly changed stock"
                key(b"\x1b[19~") # F8 write off the whole list
                wait_stock(8)
                assert stock(second)==50, f"Wrong batch stock: {stock(second)}"
                assert code.encode() not in transcript and second_code.encode() not in transcript, "Scan was displayed"
                # Restore first stock and replenish second using the same batch UI.
                key(code.encode()+b"\r")
                key(code.encode()+b"\r")
                key(second_code.encode()+b"\r")
                key(b"\x1b[18~"); key(b"\x7f100\r")
                key(b"\x1b[C")  # focus doesn't choose batch direction
                key(b"\x1bOS")  # F4 always replenishes the whole list
                wait_stock(10)
                assert stock(second)==150
                assert not (root/"terminal"/"pending.json").exists()
                # Zero stock: arrow navigation cannot change the shortcut semantics.
                empty_code="0123456789013"
                empty_item=api("item",dict(title="Empty fixture",quantity=0,codes=[empty_code]))["data"]["payload"]["id"]
                key(empty_code.encode()+b"\r")
                key(b"\x1b[C")  # focus the single replenishment button
                key(b"\x1b[19~")  # F8 must still be write-off; no mutation at zero
                assert stock(empty_item)==0
                key(b"\x1bOS")  # F4 always replenishes
                assert stock(empty_item)==1
                assert b"\x1b[?25h" not in transcript, "Hardware cursor was shown inside TUI"
                key(b"\x1b[21~")
                drain(.5)
                assert client.wait(timeout=5)==0
                # Simulate the server having committed a request whose response
                # was lost before the terminal could delete its pending record.
                body={"request_id":"0123456789abcdef0123456789abcdef","type":"operation.writeoff","payload":[{"code":code,"item_id":item,"quantity":1}]}
                api("operation",body)
                assert stock()==9
                actor=api("system/session")["user"]["id"]
                pending=root/"terminal"/"pending.json"
                pending.write_text(json.dumps({"server":origin,"actor":actor,"body":body}))
                os.close(fd)
                fd,slave=pty.openpty()
                fcntl.ioctl(slave,termios.TIOCSWINSZ,struct.pack("HHHH",24,80,0,0))
                client=subprocess.Popen([str(terminal),"--server",origin,"--config-dir",str(root/"terminal")],stdin=slave,stdout=slave,stderr=slave,cwd=root,env={**os.environ,"TERM":"xterm-256color"})
                os.close(slave)
                drain(1)
                key(b"\x1b[20~")  # F9: repeat original request, never a new write-off
                for _ in range(30):
                    if not pending.exists(): break
                    drain(.1)
                assert not pending.exists(), "Duplicate request was not resolved"
                assert stock()==9, "Duplicate request changed stock"
                key(b"\x1b[21~")
                drain(.5)
                assert client.wait(timeout=5)==0
                print("Terminal PTY: menu, scan, Russian layout, quantities, two-item batch write-off/replenishment, fast mode, idempotency — OK")
            finally:
                if client is not None and client.poll() is None: client.kill();client.wait()
                if fd is not None: os.close(fd)
                proc.terminate()
                try:proc.wait(timeout=5)
                except subprocess.TimeoutExpired:proc.kill();proc.wait()
if __name__=="__main__":
    main()
