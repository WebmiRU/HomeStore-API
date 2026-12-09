#!/usr/bin/env python3
"""Build a self-contained executable or prepare embedded assets for IDE runs."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FRONTEND_ROOT = ROOT / "frontend"


def run(args, cwd, env=None):
    subprocess.run(args, cwd=cwd, env=env, check=True)


def install_dev_assets(public, dest):
    """Stage a complete SPA before replacing the ignored local dist directory."""
    with tempfile.TemporaryDirectory(prefix=".webui-stage-", dir=dest.parent) as tmp:
        tmp = Path(tmp)
        stage, backup = tmp / "new", tmp / "old"
        shutil.copytree(public, stage)
        marker = dest / "BUILD_REQUIRED.txt"
        if marker.is_file():
            shutil.copy2(marker, stage / marker.name)
        if dest.exists():
            dest.rename(backup)
        try:
            stage.rename(dest)
        except OSError:
            if backup.exists():
                backup.rename(dest)
            raise


def release_directory(output, target_os, arch):
    """Keep operating systems and non-default architectures separate."""
    directory = output / target_os
    return directory if arch == "amd64" else directory / arch


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--frontend", type=Path, help="Local HomeStore-WWW checkout (copied, never modified)"
    )
    parser.add_argument(
        "--frontend-only",
        action="store_true",
        help="Generate local internal/webui/dist assets for GoLand/go run; do not build a binary",
    )
    parser.add_argument(
        "--os",
        choices=["windows", "linux", "darwin"],
        default="windows" if os.name == "nt" else "linux",
    )
    parser.add_argument("--arch", choices=["amd64", "arm64"], default="amd64")
    parser.add_argument("--output", type=Path, default=ROOT / "build")
    opts = parser.parse_args()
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
            dest = ROOT / "internal" / "webui" / "dist"
            install_dev_assets(public, dest)
            print(f"Frontend ready: {dest}")
            print("Rebuild/restart HomeStore in GoLand or with go run.")
            return
        # Copy only Go build inputs, not demo catalogs, private data or CI checkouts.
        backend.mkdir()
        for filename in ("go.mod", "go.sum"):
            shutil.copy2(ROOT / filename, backend / filename)
        for directory in ("cmd", "internal"):
            shutil.copytree(ROOT / directory, backend / directory)
        dest = backend / "internal" / "webui" / "dist"
        shutil.rmtree(dest)
        shutil.copytree(public, dest)
        env = dict(os.environ, CGO_ENABLED="0", GOOS=opts.os, GOARCH=opts.arch)
        run(["go", "mod", "tidy"], backend, env)
        run(
            [
                "go",
                "build",
                "-tags=nodynamic",
                "-trimpath",
                "-ldflags=-s -w",
                "-o",
                str(target),
                "./cmd/homestore",
            ],
            backend,
            env,
        )
    print(f"Built {target}")
    print("Static frontend and PDF fonts are embedded; no external frontend directory required.")


if __name__ == "__main__":
    main()
