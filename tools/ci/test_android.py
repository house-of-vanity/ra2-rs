import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location("android", Path(__file__).with_name("android.py"))
android = importlib.util.module_from_spec(spec)
spec.loader.exec_module(android)


class AndroidTests(unittest.TestCase):
    def test_version_codes_increase_with_releases(self):
        order = ["0.1.0-rc5", "0.1.0-rc6", "0.1.0-rc10", "0.1.0", "0.1.1-rc1", "0.2.0-rc1", "1.0.0"]
        codes = [android.version_code(v) for v in order]
        self.assertEqual(codes, sorted(codes))
        self.assertEqual(len(set(codes)), len(codes))
        self.assertEqual(android.version_code("0.1.0-rc6"), 1000006)

    def test_tags(self):
        self.assertEqual(android.version_name("v0.1.0-rc6"), "0.1.0-rc6")
        for bad in ("0.1.0", "v0.1", "v0.1.0-beta1", "v0.1.0-rc0", "v01.0.0"):
            with self.assertRaises(ValueError):
                android.version_name(bad)

    def test_release_candidates_are_a_separate_app_and_pointer(self):
        self.assertEqual(android.package_for("0.1.0-rc6"), "cy.hexor.ra2rs.rc")
        self.assertEqual(android.package_for("0.1.0"), "cy.hexor.ra2rs")
        self.assertEqual(android.pointer_for("0.1.0-rc6"), "latest-rc.json")
        self.assertEqual(android.pointer_for("0.1.0"), "latest.json")

    def test_ranges(self):
        with self.assertRaises(ValueError):
            android.version_code("2.0.0")
        with self.assertRaises(ValueError):
            android.version_code("0.1000.0")

    def test_cargo_version_is_a_release_version(self):
        android.version_code(android.cargo_version())


if __name__ == "__main__":
    unittest.main()
