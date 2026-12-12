#!/usr/bin/env python3
"""Regression tests for distributable archive isolation and verification."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import zipfile

spec = importlib.util.spec_from_file_location("package_release", Path(__file__).with_name("package-release.py"))
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)


class ReleaseTest(unittest.TestCase):
    def test_isolated_archive_and_manifest(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            data = root / "data"
            front = data / "frontend"
            fonts = data / "fonts"
            (front / "_nuxt").mkdir(parents=True)
            (front / "_nuxt/app.js").write_text("app")
            (front / "index.html").write_text("index")
            (front / "scanner.html").write_text("scanner")
            (front / "locales").mkdir()
            (front / "locales/ru.json").write_text('{"name":"default"}')
            (front / "locales/en.json").write_text('{"name":"English"}')
            fonts.mkdir()
            (fonts / "robotocondensedb.z").write_bytes(b"font")
            (data / "locales").mkdir()
            (data / "locales/ru.json").write_text('{"name":"PRIVATE"}')
            (data / "database.sqlite").write_bytes(b"PRIVATE")
            (data / "files").mkdir()
            (data / "files/image.jpg").write_bytes(b"PRIVATE")
            (data / "backups").mkdir()
            (data / "backups/backup.zip").write_bytes(b"PRIVATE")
            (root / "config.json").write_text("PRIVATE")
            binary = root / "homestore"
            binary.write_bytes(b"executable")
            path = release.archive(binary, front, fonts, root / "out", "0.1.0", "test-sha", "linux")
            manifest = release.verify(path)
            self.assertEqual(manifest["commit"], "test-sha")
            with zipfile.ZipFile(path) as z:
                self.assertEqual(z.read("data/locales/ru.json"), b'{"name":"default"}')
                self.assertTrue(z.getinfo("homestore").external_attr >> 16 & 0o111)
                for name in z.namelist():
                    self.assertNotIn(b"PRIVATE", z.read(name))
                self.assertNotIn("config.json", z.namelist())
                self.assertNotIn("data/database.sqlite", z.namelist())
                self.assertFalse(any(name.startswith("data/files/") or name.startswith("data/backups/") for name in z.namelist()))
            self.assertEqual(path.with_suffix(".zip.sha256").read_text().split()[0], release.digest(path))
            self.assertEqual((data / "locales/ru.json").read_text(), '{"name":"PRIVATE"}')
            # A modified member must not verify, even with a valid ZIP CRC.
            corrupt = root / "modified.zip"
            with zipfile.ZipFile(path) as original, zipfile.ZipFile(corrupt, "w") as modified:
                for name in original.namelist():
                    modified.writestr(name, b"tampered" if name == "homestore" else original.read(name))
            with self.assertRaisesRegex(ValueError, "Hash mismatch"):
                release.verify(corrupt)

            # A valid-looking extra file is not allowed outside the manifest.
            with zipfile.ZipFile(path, "a") as z:
                z.writestr("config.json", "{}")
            with self.assertRaisesRegex(ValueError, "disagree"):
                release.verify(path)


if __name__ == "__main__":
    unittest.main()
