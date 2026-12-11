#!/usr/bin/env python3
"""Build the original HomeStore NSIS installer with the Rust desktop release."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def find_makensis(explicit=None):
    if explicit:
        return str(Path(explicit).resolve(strict=True))
    found = shutil.which("makensis.exe")
    if found:
        return found
    for key in ("ProgramFiles(x86)", "ProgramFiles"):
        if os.environ.get(key):
            p = Path(os.environ[key]) / "NSIS" / "makensis.exe"
            if p.is_file():
                return str(p)
    raise SystemExit("Install NSIS 3.x or pass --makensis PATH")


def build_release():
    icon = None
    with subprocess.Popen(
        ["cargo", "build", "--release", "--features", "desktop",
         "--message-format=json-render-diagnostics"],
        cwd=ROOT, stdout=subprocess.PIPE, text=True, encoding="utf-8",
        errors="replace"
    ) as proc:
        for line in proc.stdout:
            try:
                event = json.loads(line)
            except ValueError:
                print(line.rstrip())
                continue
            if event.get("reason") == "compiler-message":
                sys.stderr.write(event.get("message", {}).get("rendered") or "")
            if event.get("reason") == "build-script-executed":
                path = Path(event["out_dir"]) / "HomeStore-installer.ico"
                if path.is_file() and "homestore-rust" in event.get("package_id", ""):
                    icon = path
        if proc.wait():
            raise SystemExit("Rust desktop build failed")
    if icon is None:
        raise SystemExit("Cargo did not report the HomeStore installer icon")
    return icon


def build_installer(makensis, output, binary, public, fonts, icon):
    # Same NSIS file as final Go version. Stage only clean distribution files,
    # never copy config.json, database, image originals or backup archives.
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="homestore-setup-") as tmp:
        stage = Path(tmp)
        payload = stage / "payload"
        payload.mkdir()
        shutil.copy2(binary, payload / "HomeStore.exe")
        shutil.copytree(public, payload / "data/frontend")
        shutil.copytree(fonts, payload / "data/fonts")
        installer = stage / "HomeStore-Setup.exe"
        subprocess.run([
            makensis, "/INPUTCHARSET", "UTF8",
            "/DPAYLOAD_EXE=" + str(payload / "HomeStore.exe"),
            "/DPAYLOAD_FRONTEND=" + str(payload / "data/frontend/*"),
            "/DPAYLOAD_FONTS=" + str(payload / "data/fonts/*"),
            "/DOUTPUT=" + str(installer),
            "/DAPPICON=" + str(icon),
            str(ROOT / "legacy/go/installer/windows/HomeStore.nsi"),
        ], cwd=ROOT, check=True)
        if not installer.is_file() or not installer.stat().st_size:
            raise SystemExit("NSIS did not generate the installer")
        dest = output / installer.name
        with tempfile.TemporaryDirectory(prefix=".setup-stage-", dir=output) as temp:
            staged = Path(temp) / installer.name
            shutil.copy2(installer, staged)
            os.replace(staged, dest)
    with dest.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    dest.with_suffix(".exe.sha256").write_text(f"{digest}  {dest.name}\n", encoding="ascii")
    print(f"Installer: {dest} ({dest.stat().st_size/1048576:.2f} MiB)")
    print(f"Installer SHA-256: {digest}")
    print("Unsigned installer; recipients do not need Rust, Node.js or Docker.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--makensis")
    parser.add_argument("--skip-frontend", action="store_true")
    parser.add_argument("--output", type=Path, default=ROOT / "build/rust/windows")
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("Build the native Windows installer on Windows")
    nsis = find_makensis(args.makensis)
    icon = build_release()
    output = args.output.resolve()
    cmd = [sys.executable, str(ROOT / "scripts/build-portable.py"),
           "--skip-build", "--output", str(output)]
    if args.skip_frontend:
        cmd.append("--skip-frontend")
    subprocess.run(cmd, check=True, cwd=ROOT)
    build_installer(nsis, output, output / "HomeStore.exe",
                    output / "data/frontend", output / "data/fonts", icon)


if __name__ == "__main__":
    main()
