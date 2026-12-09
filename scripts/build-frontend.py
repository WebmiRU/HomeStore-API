#!/usr/bin/env python3
"""Build the bundled static Nuxt frontend for the next GoLand/Go build."""
import subprocess
import sys
from pathlib import Path

if __name__ == "__main__":
    script = Path(__file__).with_name("build-portable.py")
    raise SystemExit(
        subprocess.call([sys.executable, str(script), "--frontend-only", *sys.argv[1:]])
    )
