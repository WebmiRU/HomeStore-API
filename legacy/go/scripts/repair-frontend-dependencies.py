import json
import subprocess
from pathlib import Path

# Use npm's resolver and registry integrity metadata, never fabricate lock entries.
root = Path(__file__).resolve().parents[1] / "frontend"
package = root / "package.json"


def npm(*args, check=True):
    return subprocess.run(["npm", *args], cwd=root, check=check)


def audit():
    result = subprocess.run(
        ["npm", "audit", "--package-lock-only", "--json"],
        cwd=root,
        text=True,
        stdout=subprocess.PIPE,
        check=False,
    )
    report = json.loads(result.stdout)
    if "error" in report or "vulnerabilities" not in report:
        raise SystemExit("npm audit unavailable; refusing to publish an unverified lockfile")
    return report


def main():
    npm("audit", "fix", "--package-lock-only", "--ignore-scripts", check=False)
    npm("update", "tar", "minimatch", "--package-lock-only", "--ignore-scripts")
    report = audit()
    vulnerable = report["vulnerabilities"]
    print("Remaining after normal resolution:", list(vulnerable))
    # Only use a targeted override when normal resolution cannot fix the
    # specific advisory. Other major-version upgrades require review.
    if "tar" in vulnerable or "minimatch" in vulnerable:
        manifest = json.loads(package.read_text(encoding="utf-8"))
        overrides = manifest.setdefault("overrides", {})
        if "tar" in vulnerable:
            overrides["tar"] = "^8.1.5"
        if "minimatch" in vulnerable:
            # Keep unrelated legacy glob consumers on their original major.
            overrides.setdefault("readdir-glob", {})["minimatch"] = "^11.0.8"
        package.write_text(json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        npm("install", "--package-lock-only", "--ignore-scripts")
        # npm can retain an old nested resolution after adding overrides.
        # Inspect the actual resolved versions, then retry with a fresh lock
        # only if the existing lock still has findings. The CI jobs must
        # validate the resulting lock and build on both supported hosts.
        npm("ls", "minimatch", "tar", "--package-lock-only", "--all", check=False)
        if audit()["vulnerabilities"]:
            npm("update", "minimatch", "tar", "--package-lock-only", "--ignore-scripts")
        if audit()["vulnerabilities"]:
            print("Existing lock retains vulnerable resolutions; resolving from manifest", flush=True)
            (root / "package-lock.json").unlink()
            npm("install", "--package-lock-only", "--ignore-scripts")
        npm("ls", "minimatch", "tar", "--package-lock-only", "--all", check=False)
    final = audit()
    print(json.dumps(final, indent=2))
    if final["vulnerabilities"]:
        raise SystemExit("Unresolved advisories; no dependency changes published")


if __name__ == "__main__":
    main()
