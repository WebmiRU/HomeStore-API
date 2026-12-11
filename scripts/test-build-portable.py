#!/usr/bin/env python3
import importlib.util
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("build_portable", Path(__file__).with_name("build-portable.py"))
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)


class PackageTest(unittest.TestCase):
    def test_existing_runtime_data_is_preserved(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            frontend = root / "frontend"
            fonts = root / "fonts"
            (frontend / "_nuxt").mkdir(parents=True)
            (frontend / "index.html").write_text("new")
            (frontend / "scanner.html").write_text("scanner")
            fonts.mkdir()
            (fonts / "robotocondensedb.z").write_bytes(b"font-test")
            binary = root / "app"
            binary.write_bytes(b"binary")
            out = root / "output"
            (out / "data" / "frontend").mkdir(parents=True)
            (out / "data" / "frontend" / "old.js").write_text("old")
            (out / "data" / "database.sqlite").write_bytes(b"database")
            (out / "config.json").write_text("config")
            (out / "data" / "files").mkdir()
            (out / "data" / "files" / "photo.jpg").write_bytes(b"photo")
            dest = builder.package(binary, out, frontend, fonts)
            self.assertEqual(dest.read_bytes(), b"binary")
            self.assertEqual((out / "data" / "frontend" / "scanner.html").read_text(), "scanner")
            self.assertEqual((out / "data" / "fonts" / "robotocondensedb.z").read_bytes(), b"font-test")
            self.assertEqual((out / "config.json").read_text(), "config")
            self.assertEqual((out / "data" / "database.sqlite").read_bytes(), b"database")
            self.assertEqual((out / "data" / "files" / "photo.jpg").read_bytes(), b"photo")
            self.assertFalse((out / "data" / "frontend" / "old.js").exists())


if __name__ == "__main__":
    unittest.main()
