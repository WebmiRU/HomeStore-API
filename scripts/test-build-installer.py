"""Installer crash classification without launching the Rust compiler."""
import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location("installer", Path(__file__).with_name("build-installer.py"))
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class CrashTests(unittest.TestCase):
    def test_windows_crashes(self):
        for message in ("0xc000001d", "STATUS_ILLEGAL_INSTRUCTION",
                        "0xC0000005", "STATUS_ACCESS_VIOLATION"):
            self.assertTrue(installer.compiler_crash(message), message)

    def test_normal_compiler_error(self):
        self.assertFalse(installer.compiler_crash("error[E0308]: mismatched types"))


class WindowsVersionTests(unittest.TestCase):
    def test_numeric_version(self):
        self.assertEqual(installer.windows_numeric_version("0.9.0"), "0.9.0.0")
        self.assertEqual(installer.windows_numeric_version("1.0.0"), "1.0.0.0")
        self.assertEqual(installer.windows_numeric_version("0.0.0-dev+123456abcdef"), "0.0.0.0")
        for value in ("1.2", "1.2.65536", "1.02.3"):
            with self.assertRaises(ValueError):
                installer.windows_numeric_version(value)


if __name__ == "__main__":
    unittest.main()
