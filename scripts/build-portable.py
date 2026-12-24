#!/usr/bin/env python3
"""Build a native Rust HomeStore distribution; never package user data."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
from release_version import resolve_version, cargo_build_env, require_binary_identity

ROOT = Path(__file__).resolve().parents[1]
PUBLIC = ROOT / "frontend" / ".output" / "public"
FONTS = ROOT / "resources" / "fonts"


def publish_dir(source: Path, dest: Path):
    """Replace only generated assets, keeping the previous version on failure."""
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.is_symlink() or (dest.exists() and not dest.is_dir()):
        raise RuntimeError(f"Refusing unexpected asset destination: {dest}")
    stage = Path(tempfile.mkdtemp(prefix=".asset-stage-", dir=dest.parent))
    old, new = stage / "old", stage / "new"
    try:
        shutil.copytree(source, new)
        if dest.exists():
            dest.rename(old)
        try:
            new.rename(dest)
        except OSError:
            if old.exists():
                old.rename(dest)
            raise
        if old.exists():
            shutil.rmtree(old)
    finally:
        if not old.exists():
            shutil.rmtree(stage, ignore_errors=True)


def publish_binary(source: Path, dest: Path):
    dest.parent.mkdir(parents=True, exist_ok=True)
    if dest.is_symlink():
        raise RuntimeError(f"Refusing symlink executable: {dest}")
    with tempfile.TemporaryDirectory(prefix=".binary-stage-", dir=dest.parent) as tmp:
        staged = Path(tmp) / dest.name
        shutil.copy2(source, staged)
        os.replace(staged, dest)


def seed_locales(frontend: Path, data: Path):
    source = frontend / "locales"
    if not source.is_dir():
        return
    dest = data / "locales"
    if dest.is_symlink() or (dest.exists() and not dest.is_dir()):
        raise RuntimeError(f"Unexpected locale directory: {dest}")
    dest.mkdir(parents=True, exist_ok=True)
    for code in ("ru", "en"):
        path = dest / (code + ".json")
        if not path.exists() and not path.is_symlink():
            with path.open("xb") as file:
                file.write((source / path.name).read_bytes())


def package(binary: Path, output: Path, frontend: Path = PUBLIC, fonts: Path = FONTS):
    if not binary.is_file():
        raise RuntimeError(f"Missing Rust release binary: {binary}")
    if not (frontend / "index.html").is_file() or not (frontend / "_nuxt").is_dir() or not (frontend / "scanner.html").is_file():
        raise RuntimeError("Missing compiled Nuxt frontend; run npm run generate")
    if not (fonts / "robotocondensedb.z").is_file():
        raise RuntimeError("Missing external PDF font resources")
    output.mkdir(parents=True, exist_ok=True)
    if (output / "data").is_symlink():
        raise RuntimeError("Refusing symlink data directory")
    publish_dir(frontend, output / "data" / "frontend")
    publish_dir(fonts, output / "data" / "fonts")
    seed_locales(frontend, output / "data")
    name = "HomeStore.exe" if os.name == "nt" else "homestore"
    dest = output / name
    publish_binary(binary, dest)
    return dest


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="Destination directory (default: project root for --frontend-only, build/<platform> otherwise)")
    parser.add_argument("--skip-build", action="store_true", help="Use existing target/release binary")
    parser.add_argument("--binary", type=Path, help="Explicit executable path (requires --skip-build)")
    parser.add_argument("--skip-frontend", action="store_true", help="Use existing generated frontend")
    parser.add_argument("--frontend-only", action="store_true", help="Publish frontend and fonts to local data/")
    args = parser.parse_args()
    if args.binary is not None and (not args.skip_build or args.frontend_only):
        parser.error("--binary requires --skip-build without --frontend-only")
    if not args.skip_frontend:
        npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
        if not npm:
            raise SystemExit("Node/npm required only to build the frontend")
        env = dict(os.environ, NUXT_TELEMETRY_DISABLED="1")
        subprocess.run([npm, "ci"], cwd=ROOT / "frontend", env=env, check=True)
        subprocess.run([npm, "run", "generate"], cwd=ROOT / "frontend", env=env, check=True)
    if args.frontend_only:
        if not (PUBLIC / "index.html").is_file() or not (PUBLIC / "_nuxt").is_dir() or not (PUBLIC / "scanner.html").is_file():
            raise SystemExit("Frontend build is incomplete")
        if not (FONTS / "robotocondensedb.z").is_file():
            raise SystemExit("Missing external fonts")
        output = args.output.resolve() if args.output else ROOT
        data = output / "data"
        if data.is_symlink():
            raise RuntimeError("Refusing symlink data directory")
        publish_dir(PUBLIC, data / "frontend")
        publish_dir(FONTS, data / "fonts")
        seed_locales(PUBLIC, data)
        print(f"Updated {data / 'frontend'} and fonts; user data unchanged.")
        return
    if not args.skip_build:
        version, commit = resolve_version()
        print(f"Building HomeStore v{version} (Cargo package version 0.0.0 is a placeholder)", flush=True)
        subprocess.run(["cargo", "build", "--locked", "--release"] + (["--features", "desktop"] if os.name == "nt" else []), cwd=ROOT, env=cargo_build_env(version, commit, HOMESTORE_DISTRIBUTION="windows" if os.name == "nt" else "portable"), check=True)
    binary = args.binary.resolve() if args.binary else ROOT / "target" / "release" / ("homestore-rust.exe" if os.name == "nt" else "homestore-rust")
    if not args.skip_build:
        require_binary_identity(binary, version, commit)
    output = args.output.resolve() if args.output else ROOT / "build" / platform.system().lower()
    dest = package(binary, output)
    with dest.open("rb") as stream:
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    print(f"Executable: {dest}")
    print(f"Size: {dest.stat().st_size / 1048576:.2f} MiB ({dest.stat().st_size:,} bytes)")
    print(f"SHA-256: {digest}")
    print("Copy executable, data/frontend, data/fonts and data/locales together. No Node or Rust required at runtime.")


if __name__ == "__main__":
    main()
