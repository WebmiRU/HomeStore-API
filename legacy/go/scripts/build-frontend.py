#!/usr/bin/env python3
"""Generate data/frontend for a local development run; no Go rebuild needed."""
import subprocess
import sys
from pathlib import Path

if __name__ == "__main__":
    script = Path(__file__).with_name("build-portable.py")
    raise SystemExit(
        subprocess.call([sys.executable, str(script), "--frontend-only", *sys.argv[1:]])
    )
