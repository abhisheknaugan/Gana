import tempfile
import unittest
from pathlib import Path

from package_game import package, safe_name, verify


class PackageTests(unittest.TestCase):
    def test_reproducible_package_and_no_overwrite(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            executable = root / "game.exe"
            executable.write_bytes(b"game")
            assets = root / "assets"
            assets.mkdir()
            (assets / "level.bin").write_bytes(b"level")
            first, second = root / "a.zip", root / "b.zip"
            package(executable, assets, first, "windows")
            package(executable, assets, second, "windows")
            verify(first)
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with self.assertRaises(FileExistsError):
                package(executable, assets, first, "windows")

    def test_rejects_unsafe_names(self):
        for name in ("../x", "/x", "a\\b", "a//b", "C:/x"):
            with self.assertRaises(ValueError):
                safe_name(name)


if __name__ == "__main__":
    unittest.main()
