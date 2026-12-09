#!/usr/bin/env python3
"""Build a portable application directory with external static frontend."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
FRONTEND_ROOT = ROOT / "frontend"
FONT_ROOT = ROOT / "resources" / "fonts"


def run(args, cwd, env=None):
    subprocess.run(args, cwd=cwd, env=env, check=True)


def rename_asset_directory(source, target):
    """Retry transient Windows sharing violations without modifying live files."""
    for attempt in range(10):
        try:
            source.rename(target)
            return
        except OSError as exc:
            if getattr(exc, "winerror", None) not in (5, 32, 33) or attempt == 9:
                raise
            if attempt == 0:
                print(f"Waiting for Windows to release {source} ...", flush=True)
            time.sleep(0.5)


def install_dev_assets(public, dest):
    """Stage an installation resource directory before replacing only that directory."""
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = Path(tempfile.mkdtemp(prefix=".webui-stage-", dir=dest.parent))
    stage, backup = tmp / "new", tmp / "old"
    published = False
    try:
        shutil.copytree(public, stage)
        if dest.exists():
            rename_asset_directory(dest, backup)
        try:
            rename_asset_directory(stage, dest)
            published = True
        except OSError:
            if backup.exists():
                try:
                    rename_asset_directory(backup, dest)
                except OSError as exc:
                    raise SystemExit(
                        f"Cannot restore {dest}: {exc}\n"
                        f"Previous assets preserved at {backup}. "
                        "Close HomeStore and restore this directory before rebuilding."
                    ) from exc
            raise
    except OSError as exc:
        if getattr(exc, "winerror", None) in (5, 32, 33):
            raise SystemExit(
                f"Cannot update {dest}: {exc}\n"
                "Stop HomeStore (including GoLand Run/Debug), close programs using "
                "this directory, then run the build again."
            ) from exc
        raise
    finally:
        # Never delete the only copy of the previous assets if rollback fails.
        if published or not backup.exists():
            shutil.rmtree(tmp, ignore_errors=True)


def release_directory(output, target_os, arch):
    """Keep operating systems and non-default architectures separate."""
    directory = output / target_os
    return directory if arch == "amd64" else directory / arch


def find_makensis():
    found = shutil.which("makensis.exe" if os.name == "nt" else "makensis")
    if found:
        return found
    if os.name == "nt":
        for key in ("ProgramFiles(x86)", "ProgramFiles"):
            directory = os.environ.get(key)
            if directory:
                candidate = Path(directory) / "NSIS" / "makensis.exe"
                if candidate.is_file():
                    return str(candidate)
    raise SystemExit(
        "NSIS (makensis) is required for a Windows installer build. "
        "Install NSIS 3.x, or use --portable-only."
    )


def windows_resources(backend, temporary, arch, override):
    source_dir = ROOT / "installer" / "windows"
    icon = temporary / "HomeStore.ico"
    custom = override or source_dir / "HomeStore.ico"
    if custom.is_file():
        shutil.copy2(custom, icon)
    elif override is not None:
        raise SystemExit(f"Icon not found: {override}")
    else:
        run(
            [
                "go", "run", "./scripts/windowsicon",
                str(source_dir / "HomeStore-large.png"),
                str(source_dir / "HomeStore-small.png"), str(icon),
            ],
            ROOT,
        )
    run(
        [
            "go",
            "run",
            "github.com/tc-hib/go-winres@v0.3.3",
            "simply",
            "--arch",
            arch,
            "--out",
            "rsrc",
            "--icon",
            str(icon),
            "--manifest",
            "gui",
            "--product-name",
            "HomeStore",
            "--file-description",
            "HomeStore",
            "--original-filename",
            "HomeStore.exe",
        ],
        backend / "cmd" / "homestore",
    )
    return icon


def build_installer(makensis, output, binary, public, icon, temporary):
    # Stage only distribution files. Never read or package an existing
    # installation's config, SQLite, uploaded images or backups.
    payload = temporary / "payload"
    payload.mkdir()
    shutil.copy2(binary, payload / "HomeStore.exe")
    shutil.copytree(public, payload / "data" / "frontend")
    shutil.copytree(FONT_ROOT, payload / "data" / "fonts")
    installer = temporary / "HomeStore-Setup.exe"
    prefix = "/D" if os.name == "nt" else "-D"
    run(
        [
            makensis,
            "/INPUTCHARSET" if os.name == "nt" else "-INPUTCHARSET",
            "UTF8",
            prefix + "PAYLOAD_EXE=" + str(payload / "HomeStore.exe"),
            prefix + "PAYLOAD_FRONTEND=" + str(payload / "data" / "frontend" / "*"),
            prefix + "PAYLOAD_FONTS=" + str(payload / "data" / "fonts" / "*"),
            prefix + "OUTPUT=" + str(installer),
            prefix + "APPICON=" + str(icon),
            str(ROOT / "installer" / "windows" / "HomeStore.nsi"),
        ],
        ROOT,
    )
    if not installer.is_file() or installer.stat().st_size == 0:
        raise SystemExit("NSIS did not generate the installer")
    with tempfile.TemporaryDirectory(prefix=".setup-stage-", dir=output) as stage:
        staged = Path(stage) / installer.name
        shutil.copy2(installer, staged)
        os.replace(staged, output / installer.name)
    print(f"Installer: {output / installer.name}")
    with (output / installer.name).open("rb") as stream:
        print(f"Installer SHA-256: {hashlib.file_digest(stream, 'sha256').hexdigest()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--frontend", type=Path, help="Local HomeStore-WWW checkout (copied, never modified)"
    )
    parser.add_argument(
        "--frontend-only",
        action="store_true",
        help="Generate local data/frontend assets for GoLand/go run; do not build a binary",
    )
    parser.add_argument(
        "--os",
        choices=["windows", "linux", "darwin"],
        default="windows" if os.name == "nt" else "linux",
    )
    parser.add_argument("--arch", choices=["amd64", "arm64"], default="amd64")
    parser.add_argument("--output", type=Path, default=ROOT / "build")
    parser.add_argument(
        "--portable-only", action="store_true", help="Skip NSIS for a Windows build"
    )
    parser.add_argument("--icon", type=Path, help="Override the default Windows ICO")
    opts = parser.parse_args()
    if not (FONT_ROOT / "robotocondensedb.z").is_file():
        raise SystemExit("Missing PDF font resources in resources/fonts")
    makensis = (
        find_makensis()
        if opts.os == "windows" and not opts.frontend_only and not opts.portable_only
        else None
    )
    npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
    if not npm:
        raise SystemExit("Node.js/npm required on build machine only")
    output = release_directory(opts.output.resolve(), opts.os, opts.arch)
    if not opts.frontend_only:
        output.mkdir(parents=True, exist_ok=True)
    target = output / ("HomeStore.exe" if opts.os == "windows" else "homestore")
    with tempfile.TemporaryDirectory(prefix="homestore-build-") as tmp:
        tmp = Path(tmp)
        frontend = tmp / "www"
        backend = tmp / "api"
        source = (opts.frontend or FRONTEND_ROOT).resolve()
        shutil.copytree(
            source,
            frontend,
            ignore=shutil.ignore_patterns(".git", "node_modules", ".nuxt", ".output"),
        )
        # A nonempty relative API origin produces same-origin /image URLs.
        # The Go gateway strips the /api prefix for frontend requests.
        env = dict(os.environ, NUXT_TELEMETRY_DISABLED="1")
        run([npm, "ci"], frontend, env)
        run([npm, "run", "generate"], frontend, env)
        public = frontend / ".output" / "public"
        if not (public / "index.html").is_file() or not (public / "_nuxt").is_dir():
            raise SystemExit("Nuxt did not generate a complete static SPA")
        if opts.frontend_only:
            dest = ROOT / "data" / "frontend"
            install_dev_assets(public, dest)
            install_dev_assets(FONT_ROOT, ROOT / "data" / "fonts")
            print(f"Frontend ready: {dest}")
            print("Rebuild/restart HomeStore in GoLand or with go run.")
            return
        # Copy only Go build inputs, not demo catalogs, private data or CI checkouts.
        backend.mkdir()
        for filename in ("go.mod", "go.sum"):
            shutil.copy2(ROOT / filename, backend / filename)
        for directory in ("cmd", "internal"):
            shutil.copytree(ROOT / directory, backend / directory)
        compiled = tmp / target.name
        tags = "nodynamic,release"
        ldflags = "-s -w"
        if opts.os == "windows":
            icon = windows_resources(
                backend, tmp, opts.arch, opts.icon.resolve() if opts.icon else None
            )
            tags += ",desktop"
            ldflags += " -H=windowsgui"
        env = dict(os.environ, CGO_ENABLED="0", GOOS=opts.os, GOARCH=opts.arch)
        run(["go", "mod", "tidy"], backend, env)
        run(
            [
                "go",
                "build",
                "-tags=" + tags,
                "-trimpath",
                "-ldflags=" + ldflags,
                "-o",
                str(compiled),
                "./cmd/homestore",
            ],
            backend,
            env,
        )
        # Publish only generated assets and the executable. Never replace
        # config.json, SQLite, image storage or backups in the build directory.
        install_dev_assets(public, output / "data" / "frontend")
        install_dev_assets(FONT_ROOT, output / "data" / "fonts")
        # Replace the executable atomically on the output filesystem.
        with tempfile.TemporaryDirectory(prefix=".binary-stage-", dir=output) as stage:
            staged = Path(stage) / target.name
            shutil.copy2(compiled, staged)
            os.replace(staged, target)
        if makensis:
            print("Building NSIS installer...", flush=True)
            build_installer(makensis, output, compiled, public, icon, tmp)
            if not (output / "HomeStore-Setup.exe").is_file():
                raise SystemExit("Missing final installer")
    print(f"Built {target}")
    with target.open("rb") as stream:
        print(f"Executable SHA-256: {hashlib.file_digest(stream, 'sha256').hexdigest()}")
    print(f"Static frontend: {output / 'data' / 'frontend'}")
    print(f"PDF fonts: {output / 'data' / 'fonts'}")
    print(f"Executable size: {target.stat().st_size:,} bytes")
    print("Copy the executable, data/frontend and data/fonts together.")


if __name__ == "__main__":
    main()
