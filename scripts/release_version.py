"""Resolve a HomeStore build version from the exact Git commit, not Cargo metadata."""
from pathlib import Path
import re
import os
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


def cargo_build_env(version, commit, **overrides):
    """Invalidate Cargo build-script fingerprints when HEAD or its release tag changes."""
    return dict(os.environ, **overrides, HOMESTORE_BUILD_IDENTITY=f"{version}/{commit}")


def windows_numeric_version(version):
    """Four unsigned 16-bit integers required by Windows PE resources."""
    core = version.split("-", 1)[0]
    if not TAG.fullmatch("v" + core):
        raise ValueError(f"Invalid HomeStore version: {version}")
    parts = [int(p) for p in core.split(".")]
    if any(p > 65535 for p in parts):
        raise ValueError("Windows version components must be in 0..=65535")
    return core + ".0"


def require_binary_identity(binary, version, commit):
    """Refuse to label a stale --skip-build executable as the current tag."""
    with tempfile.TemporaryDirectory(prefix="homestore-build-info-") as tmp:
        output = Path(tmp) / "build.json"
        subprocess.run([str(Path(binary).resolve()), "--build-info", str(output)],
                       check=True, timeout=15, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL)
        info = json.loads(output.read_text(encoding="utf-8"))
    if not isinstance(info, dict) or info.get("version") != version or info.get("commit") != commit:
        raise RuntimeError(f"Stale HomeStore binary: {info!r}, expected {version} / {commit}. Rebuild before packaging.")

    for key in ("target_schema_sqlite", "target_schema_postgres"):
        if type(info.get(key)) is not int or not 1 <= info[key] <= 2**63 - 1:
            raise RuntimeError(f"Missing or invalid {key} in binary build information")
    return info
