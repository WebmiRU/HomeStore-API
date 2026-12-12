#!/usr/bin/env python3
"""Create a distributable HomeStore archive from generated assets, never runtime data."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import stat
import subprocess
import sys
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def asset_files(root, prefix):
    if root.is_symlink() or not root.is_dir():
        raise ValueError(f"Invalid asset directory: {root}")
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            raise ValueError(f"Symlink in generated assets: {path}")
        if path.is_file():
            yield path, prefix + "/" + path.relative_to(root).as_posix()
        elif not path.is_dir():
            raise ValueError(f"Unsupported asset: {path}")


def archive(binary, frontend, fonts, output, version, commit="unknown", target=None):
    target = target or platform.system().lower()
    executable = "HomeStore.exe" if target == "windows" else "homestore"
    if not binary.is_file() or binary.is_symlink() or binary.stat().st_size == 0:
        raise ValueError("Missing or invalid executable")
    for path in (frontend / "index.html", frontend / "scanner.html",
                 frontend / "locales/ru.json", frontend / "locales/en.json",
                 fonts / "robotocondensedb.z"):
        if not path.is_file():
            raise ValueError(f"Missing packaged resource: {path}")
    if not (frontend / "_nuxt").is_dir():
        raise ValueError("Missing compiled frontend")
    files = [(binary, executable)]
    files += list(asset_files(frontend, "data/frontend"))
    files += list(asset_files(fonts, "data/fonts"))
    # Default locale files are taken from the generated frontend, NOT
    # data/locales in an existing installation (which may contain private edits).
    files += [(frontend / "locales" / (lang + ".json"),
               "data/locales/" + lang + ".json") for lang in ("ru", "en")]
    output.mkdir(parents=True, exist_ok=True)
    name = f"HomeStore-{version}-{target}-{platform.machine().lower()}.zip"
    dest = output / name
    checksum = dest.with_suffix(".zip.sha256")
    if dest.is_symlink() or checksum.is_symlink():
        raise ValueError("Refusing symlink output")
    with tempfile.TemporaryDirectory(prefix=".release-stage-", dir=output) as temp:
        stage = Path(temp)
        staged = stage / name
        manifest = {"version": version, "commit": commit, "platform": target, "files": {}}
        with zipfile.ZipFile(staged, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6) as z:
            for path, member in files:
                # The archive must contain the same bytes as its manifest.
                data = path.read_bytes()
                info = zipfile.ZipInfo.from_file(path, arcname=member)
                info.create_system = 3
                info.external_attr = (stat.S_IFREG | (0o755 if member == executable else 0o644)) << 16
                z.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=6)
                manifest["files"][member] = {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}
            z.writestr("manifest.json", json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
            z.writestr("START.txt",
                       "Extract all files into a new directory before launching.\n"
                       "Windows: HomeStore.exe\nLinux: chmod +x homestore && ./homestore\n"
                       "Open http://127.0.0.1:8082/ if the browser does not open.\n"
                       "Rust, Node.js and Docker are not required at runtime.\n"
                       "Do not overwrite a running installation. Back up your data before upgrading.\n"
                       "The distribution contains no database, backups or user configuration.\n")
        verify(staged)
        (stage / checksum.name).write_text(f"{digest(staged)}  {name}\n", encoding="ascii")
        os.replace(staged, dest)
        os.replace(stage / checksum.name, checksum)
    return dest


def verify(path):
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        if len(set(names)) != len(names):
            raise ValueError("Duplicate archive entry")
        manifest = json.loads(z.read("manifest.json"))
        if set(names) != set(manifest["files"]) | {"manifest.json", "START.txt"}:
            raise ValueError("Archive and manifest disagree")
        executable = "HomeStore.exe" if manifest["platform"] == "windows" else "homestore"
        for name, expected in manifest["files"].items():
            parts = name.split("/")
            if any(p in ("", ".", "..") or "\\" in p or ":" in p for p in parts):
                raise ValueError(f"Unsafe archive path: {name}")
            if name != executable and not (
                name.startswith("data/frontend/") or name.startswith("data/fonts/")
                or name in ("data/locales/ru.json", "data/locales/en.json")
            ):
                raise ValueError(f"Unexpected runtime file: {name}")
            data = z.read(name)
            if len(data) != expected["size"] or hashlib.sha256(data).hexdigest() != expected["sha256"]:
                raise ValueError(f"Hash mismatch: {name}")
        required = {executable, "data/frontend/index.html", "data/frontend/scanner.html",
                    "data/fonts/robotocondensedb.z", "data/locales/ru.json", "data/locales/en.json"}
        if not required <= set(manifest["files"]):
            raise ValueError("Incomplete distribution")
    return manifest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--frontend", type=Path, default=ROOT / "frontend/.output/public")
    parser.add_argument("--fonts", type=Path, default=ROOT / "resources/fonts")
    parser.add_argument("--output", type=Path, default=ROOT / "build/releases")
    parser.add_argument("--verify", type=Path)
    parser.add_argument("--smoke", action="store_true", help="Test the executable extracted from the newly built ZIP")
    args = parser.parse_args()
    if args.verify:
        if args.smoke:
            parser.error('--smoke is for a newly built distribution')
        verify(args.verify)
        print(f"Verified {args.verify}")
        return
    if not args.binary:
        parser.error("--binary is required unless --verify is used")
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    commit = os.environ.get("GITHUB_SHA", "unknown")
    path = archive(args.binary, args.frontend, args.fonts, args.output, version, commit)
    print(f"Clean distribution: {path}\nSHA-256: {digest(path)}")
    if args.smoke:
        # Run the existing production API smoke on the actual extracted
        # distribution rather than on the intermediate build directory.
        manifest = verify(path)
        with tempfile.TemporaryDirectory(prefix="homestore-release-smoke-") as tmp:
            root = Path(tmp)
            with zipfile.ZipFile(path) as z:
                z.extractall(root)
            executable = root / ("HomeStore.exe" if manifest["platform"] == "windows" else "homestore")
            if os.name != "nt":
                executable.chmod(0o755)
            subprocess.run([sys.executable, "-u", str(ROOT / "scripts/smoke-portable.py"), str(executable)], check=True)



if __name__ == "__main__":
    main()
