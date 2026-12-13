"""Resolve a HomeStore build version from the exact Git commit, not Cargo metadata."""
from pathlib import Path
import re
import json
import tempfile
import subprocess

ROOT = Path(__file__).resolve().parents[1]
TAG = re.compile(r"v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\Z")


def git(*args):
    try:
        return subprocess.check_output(["git", *args], cwd=ROOT, text=True,
                                       stderr=subprocess.DEVNULL).strip()
    except (OSError, subprocess.CalledProcessError):
        return ""


def resolve_version():
    commit = git("rev-parse", "HEAD") or "unknown"
    tags = [t for t in git("tag", "--points-at", "HEAD").splitlines()
            if TAG.fullmatch(t) and all(int(p) <= 4294967295 for p in t[1:].split("."))]
    if len(tags) > 1:
        raise RuntimeError("Multiple release tags on HEAD")
    return (tags[0][1:] if tags else "0.0.0-dev+" + commit[:12], commit)


def require_binary_identity(binary, version, commit):
    """Refuse to label a stale --skip-build executable as the current tag."""
    with tempfile.TemporaryDirectory(prefix="homestore-build-info-") as tmp:
        output = Path(tmp) / "build.json"
        subprocess.run([str(Path(binary).resolve()), "--build-info", str(output)],
                       check=True, timeout=15, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL)
        info = json.loads(output.read_text(encoding="utf-8"))
    if info != {"version": version, "commit": commit}:
        raise RuntimeError(f"Stale HomeStore binary: {info!r}, expected {version} / {commit}. Rebuild before packaging.")
