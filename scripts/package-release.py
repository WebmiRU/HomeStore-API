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
from release_version import resolve_version, require_binary_identity, git, TAG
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


METADATA_KEYS = ("target_schema_sqlite", "target_schema_postgres", "requires_backup", "release_notes", "sensitive_changes")


def validate_metadata(manifest, *, required=False):
    if not required and not any(key in manifest for key in METADATA_KEYS):
        return  # Packages from 0.9.0/0.9.1 have no schema metadata.
    for key in METADATA_KEYS[:2]:
        if type(manifest.get(key)) is not int or not 1 <= manifest[key] <= 2**63 - 1:
            raise ValueError(f"Invalid manifest field: {key}")
    if manifest.get("requires_backup") is not True:
        raise ValueError("Updates require a backup")
    if not isinstance(manifest.get("release_notes"), str) or len(manifest["release_notes"].encode("utf-8")) > 65536:
        raise ValueError("Invalid release notes")
    if "sensitive_changes" in manifest:
        policy = manifest["sensitive_changes"]
        if not isinstance(policy, dict) or set(policy) != {"since", "config", "storage", "user_data"}:
            raise ValueError("Invalid sensitive-change policy")
        if policy["since"] is not None and (not isinstance(policy["since"], str) or not TAG.fullmatch("v" + policy["since"])):
            raise ValueError("Invalid policy base version")
        if any(value is not None and type(value) is not bool for key, value in policy.items() if key != "since"):
            raise ValueError("Invalid sensitive-change flag")


def sensitive_policy(version):
    # A release-specific declaration is only meaningful for that exact release.
    # Skipped versions and undeclared releases must be treated conservatively.
    default = {"since": None, "config": None, "storage": None, "user_data": None}
    path = ROOT / "release-metadata.json"
    if not path.is_file():
        return default
    value = json.loads(path.read_text(encoding="utf-8"))
    return value["sensitive_changes"] if value.get("version") == version else default


def default_release_notes():
    # Use commit subjects since the previous stable release (not the tag on HEAD).
    previous = git("describe", "--tags", "--abbrev=0", "--match", "v[0-9]*", "HEAD^")
    rev = previous + "..HEAD" if TAG.fullmatch(previous) else "HEAD"
    notes = git("log", "-n", "100", "--format=%s", rev)
    return notes.encode("utf-8")[:65536].decode("utf-8", errors="ignore")


def archive(binary, frontend, fonts, output, version, commit="unknown", target=None, *, schema, release_notes=""):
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
    metadata = dest.with_suffix(".zip.manifest.json")
    if dest.is_symlink() or checksum.is_symlink() or metadata.is_symlink():
        raise ValueError("Refusing symlink output")
    with tempfile.TemporaryDirectory(prefix=".release-stage-", dir=output) as temp:
        stage = Path(temp)
        staged = stage / name
        manifest = {"version": version, "commit": commit, "platform": target,
                    "target_schema_sqlite": schema["target_schema_sqlite"],
                    "target_schema_postgres": schema["target_schema_postgres"],
                    "requires_backup": True, "release_notes": release_notes,
                    "sensitive_changes": sensitive_policy(version), "files": {}}
        validate_metadata(manifest, required=True)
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
        archive_sha = digest(staged)
        (stage / checksum.name).write_text(f"{archive_sha}  {name}\n", encoding="ascii")
        summary = {k: v for k, v in manifest.items() if k != "files"}
        summary["archive_sha256"] = archive_sha
        (stage / metadata.name).write_text(json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        os.replace(staged, dest)
        os.replace(stage / checksum.name, checksum)
        os.replace(stage / metadata.name, metadata)
    return dest


def verify(path):
    with zipfile.ZipFile(path) as z:
        names = z.namelist()
        if len(set(names)) != len(names):
            raise ValueError("Duplicate archive entry")
        manifest = json.loads(z.read("manifest.json"))
        validate_metadata(manifest)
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
    parser.add_argument("--release-notes", type=Path, help="Optional UTF-8 release notes file")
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
    version, commit = resolve_version()
    schema = require_binary_identity(args.binary, version, commit)
    expected_distribution = "windows" if os.name == "nt" else "portable"
    if schema.get("distribution") != expected_distribution:
        raise RuntimeError(f"Expected {expected_distribution} binary; rebuild the portable distribution")
    notes = args.release_notes.read_text(encoding="utf-8") if args.release_notes else default_release_notes()
    path = archive(args.binary, args.frontend, args.fonts, args.output, version, commit,
                   schema=schema, release_notes=notes)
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
