#!/usr/bin/env python3
"""Format tracked application source without touching data or generated assets."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
PRETTIER = "3.6.2"
BLACK = "25.1.0"


def run(args):
    print("+", " ".join(map(str, args[:5])), flush=True)
    subprocess.run(args, cwd=ROOT, check=True)


def executable(name):
    path = shutil.which(name)
    if not path:
        raise SystemExit(f"Required formatter executable not found: {name}")
    return path


def batches(paths, size=40):
    for start in range(0, len(paths), size):
        yield paths[start : start + size]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Check formatting without writing")
    parser.add_argument(
        "--install", action="store_true", help="Install the pinned Python formatter"
    )
    args = parser.parse_args()
    if args.install:
        run([sys.executable, "-m", "pip", "install", f"black=={BLACK}"])
    raw = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT)
    tracked = [p for p in raw.decode("utf-8").split("\0") if p]
    go_files = [
        p
        for p in tracked
        if p.endswith(".go") and p.startswith(("cmd/", "internal/", "scripts/windowsicon/"))
    ]
    python_files = [p for p in tracked if p.startswith("scripts/") and p.endswith(".py")]
    prettier_files = [
        p
        for p in tracked
        if (
            p.startswith("frontend/")
            and p.endswith((".vue", ".ts", ".js", ".mjs", ".css", ".scss", ".json"))
            and not p.endswith("package-lock.json")
            and not p.startswith("frontend/public/")
        )
    ]
    gofmt = executable("gofmt")
    npm = executable("npm")
    print(
        f"Go: {len(go_files)}, Python: {len(python_files)}, frontend/config: {len(prettier_files)}",
        flush=True,
    )
    for batch in batches(go_files):
        if args.check:
            changed = subprocess.check_output([gofmt, "-l", *batch], cwd=ROOT).decode()
            if changed:
                raise SystemExit("Go formatting required:\n" + changed)
        else:
            run([gofmt, "-w", *batch])
    if python_files:
        run(
            [
                sys.executable,
                "-m",
                "black",
                "--line-length",
                "100",
                *(["--check"] if args.check else []),
                *python_files,
            ]
        )
    for batch in batches(prettier_files):
        run(
            [
                npm,
                "exec",
                "--yes",
                f"--package=prettier@{PRETTIER}",
                "--",
                "prettier",
                "--check" if args.check else "--write",
                *batch,
            ]
        )


if __name__ == "__main__":
    main()
