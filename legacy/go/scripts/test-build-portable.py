#!/usr/bin/env python3
"""Verify platform output paths without running npm or Go."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "build_portable", Path(__file__).with_name("build-portable.py")
)
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class BuildPathsTest(unittest.TestCase):
    def test_platform_and_architecture(self):
        root = Path("build")
        for target in ("windows", "linux", "darwin"):
            self.assertEqual(builder.release_directory(root, target, "amd64"), root / target)
            self.assertEqual(
                builder.release_directory(root, target, "arm64"), root / target / "arm64"
            )


if __name__ == "__main__":
    unittest.main()
