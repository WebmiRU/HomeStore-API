#!/usr/bin/env python3
"""Build a self-contained executable. Node/npm are build-only dependencies."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
FRONTEND_REF = "d700cac2ee9dcfbc1c130277a75a5eebdcfdd4bc"

def run(args, cwd, env=None):
    subprocess.run(args, cwd=cwd, env=env, check=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontend", type=Path, help="Local HomeStore-WWW checkout (copied, never modified)")
    parser.add_argument("--os", choices=["windows", "linux", "darwin"], default="windows" if os.name == "nt" else "linux")
    parser.add_argument("--arch", choices=["amd64", "arm64"], default="amd64")
    parser.add_argument("--output", type=Path, default=ROOT / "build")
    opts = parser.parse_args()
    npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
    if not npm:
        raise SystemExit("Node.js/npm required on build machine only")
    output = opts.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    target = output / ("HomeStore.exe" if opts.os == "windows" else "homestore")
    with tempfile.TemporaryDirectory(prefix="homestore-build-") as tmp:
        tmp = Path(tmp)
        frontend = tmp / "www"
        backend = tmp / "api"
        if opts.frontend:
            shutil.copytree(opts.frontend.resolve(), frontend, ignore=shutil.ignore_patterns(".git","node_modules",".nuxt",".output"))
        else:
            run(["git","clone","--no-checkout","https://github.com/WebmiRU/HomeStore-WWW.git",str(frontend)],tmp)
            run(["git","checkout","--detach",FRONTEND_REF],frontend)
        # The Go module is now the repository root. Copy only build inputs,
        # not demo catalogs, historical references, or CI checkouts.
        backend.mkdir()
        for filename in ("go.mod", "go.sum"):
            shutil.copy2(ROOT / filename, backend / filename)
        for directory in ("cmd", "internal"):
            shutil.copytree(ROOT / directory, backend / directory)
        config = frontend / "nuxt.config.ts"
        original = config.read_text(encoding="utf-8")
        marker = "export default defineNuxtConfig({"
        if original.count(marker) != 1:
            raise SystemExit("Nuxt config changed; review portable build integration")
        config.write_text(original.replace(marker,marker+"\n  ssr: false,\n"),encoding="utf-8")
        # A nonempty relative API origin produces same-origin /image URLs.
        # The Go gateway strips the /api prefix for frontend requests.
        env = dict(os.environ, NUXT_PUBLIC_API_BASE_URL="/", NUXT_TELEMETRY_DISABLED="1")
        run([npm,"ci"],frontend,env)
        run([npm,"run","generate"],frontend,env)
        public = frontend / ".output" / "public"
        if not (public / "index.html").is_file() or not (public / "_nuxt").is_dir():
            raise SystemExit("Nuxt did not generate a complete static SPA")
        dest = backend / "internal" / "webui" / "dist"
        shutil.rmtree(dest)
        shutil.copytree(public,dest)
        env = dict(os.environ, CGO_ENABLED="0", GOOS=opts.os, GOARCH=opts.arch)
        run(["go","mod","tidy"],backend,env)
        run(["go","build","-tags=nodynamic","-trimpath","-ldflags=-s -w","-o",str(target),"./cmd/homestore"],backend,env)
    print(f"Built {target} (experimental, not a complete HomeStore release)")

if __name__ == "__main__":
    main()
