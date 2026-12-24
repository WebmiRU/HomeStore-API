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
from release_version import resolve_version, require_binary_identity, windows_numeric_version, cargo_build_env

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


def compiler_crash(message):
    text = message.lower()
    return any(marker in text for marker in (
        "0xc0000005", "status_access_violation",
        "0xc000001d", "status_illegal_instruction",
    ))


def cargo_release_attempt(opt_level=None):
    icon = binary = None
    compiler_crashed = False
    env = cargo_build_env(*resolve_version(), HOMESTORE_DISTRIBUTION="windows")
    if opt_level is not None:
        env["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = opt_level
    with subprocess.Popen(
        ["cargo", "build", "--locked", "--release", "--features", "desktop",
         "--message-format=json-render-diagnostics"],
        cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, encoding="utf-8", errors="replace", env=env
    ) as proc:
        for line in proc.stdout:
            try:
                event = json.loads(line)
            except ValueError:
                print(line.rstrip(), flush=True)
                compiler_crashed |= compiler_crash(line)
                continue
            if event.get("reason") == "compiler-message":
                rendered = event.get("message", {}).get("rendered") or ""
                sys.stderr.write(rendered)
                compiler_crashed |= compiler_crash(rendered)
            if event.get("reason") == "build-script-executed":
                path = Path(event["out_dir"]) / "HomeStore-installer.ico"
                if path.is_file() and "homestore-rust" in event.get("package_id", ""):
                    icon = path
            if (event.get("reason") == "compiler-artifact"
                    and event.get("target", {}).get("name") == "homestore-rust"
                    and event.get("executable")):
                binary = Path(event["executable"])
        status = proc.wait()
    return status, compiler_crashed or (status & 0xffffffff) in (0xc0000005, 0xc000001d), binary, icon


def build_release():
    for level in (None, "2", "1"):
        if level is not None:
            print(f"Retrying Rust release with opt-level={level} after compiler crash",
                  flush=True)
        status, crashed, binary, icon = cargo_release_attempt(level)
        if not status:
            if binary is None or not binary.is_file():
                raise SystemExit("Cargo did not report the HomeStore executable")
            if icon is None:
                raise SystemExit("Cargo did not report the HomeStore installer icon")
            return binary, icon
        if not crashed:
            break
    raise SystemExit("Rust desktop build failed. If the compiler crashed, check rustc -Vv, try cargo +stable and a clean target directory. Package a successfully built release with --skip-build.")


def existing_release(binary=None, icon=None):
    binary = (binary or ROOT / "target/release/homestore-rust.exe").resolve()
    if not binary.is_file() or not binary.stat().st_size:
        raise SystemExit(f"Missing desktop executable: {binary}. Build with --release --features desktop or pass --binary PATH.")
    if icon is None:
        # Cargo's classic layout and newer split build-directory layout.
        build = binary.parent / "build"
        candidates = [p for pattern in ("homestore-rust-*/out/HomeStore-installer.ico",
                                        "homestore-rust/*/out/HomeStore-installer.ico")
                      for p in build.glob(pattern) if p.is_file()]
        if not candidates:
            raise SystemExit(f"Missing generated NSIS icon in {build}; pass --icon PATH to HomeStore-installer.ico.")
        icon = max(candidates, key=lambda p: p.stat().st_mtime_ns)
    icon = icon.resolve()
    if not icon.is_file() or not icon.stat().st_size:
        raise SystemExit(f"Missing installer icon: {icon}")
    print(f"Using existing desktop executable (no Cargo build): {binary}", flush=True)
    print(f"Installer icon: {icon}", flush=True)
    return binary, icon

def build_installer(makensis, output, binary, public, fonts, icon):
    # Same NSIS file as final Go version. Stage only clean distribution files,
    # never copy config.json, database, image originals or backup archives.
    version, commit = resolve_version()
    require_binary_identity(binary, version, commit)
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
            "/DAPPVERSION=" + version,
            "/DAPPVERSION_NUMERIC=" + windows_numeric_version(version),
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
    parser.add_argument("--skip-build", action="store_true", help="Package an existing desktop executable without Cargo")
    parser.add_argument("--binary", type=Path, help="Existing desktop executable (requires --skip-build)")
    parser.add_argument("--icon", type=Path, help="Generated HomeStore-installer.ico (requires --skip-build)")
    parser.add_argument("--skip-frontend", action="store_true")
    parser.add_argument("--output", type=Path, default=ROOT / "build" / "windows")
    args = parser.parse_args()
    if os.name != "nt":
        raise SystemExit("Build the native Windows installer on Windows")
    if (args.binary or args.icon) and not args.skip_build:
        parser.error("--binary and --icon require --skip-build")
    nsis = find_makensis(args.makensis)
    version, commit = resolve_version()
    print(f"Building HomeStore installer v{version} (Cargo package version 0.0.0 is a placeholder)", flush=True)
    binary, icon = existing_release(args.binary, args.icon) if args.skip_build else build_release()
    # Reject stale builds before replacing portable executable or frontend assets.
    require_binary_identity(binary, version, commit)
    output = args.output.resolve()
    cmd = [sys.executable, str(ROOT / "scripts/build-portable.py"),
           "--skip-build", "--binary", str(binary), "--output", str(output)]
    if args.skip_frontend:
        cmd.append("--skip-frontend")
    subprocess.run(cmd, check=True, cwd=ROOT)
    build_installer(nsis, output, output / "HomeStore.exe",
                    output / "data/frontend", output / "data/fonts", icon)


if __name__ == "__main__":
    main()
