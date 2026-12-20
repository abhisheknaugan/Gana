import tempfile
import json
import unittest
import zipfile
from pathlib import Path

from package_game import package, safe_name, verify


class PackageTests(unittest.TestCase):
    def test_scene_package_contains_player_and_scene(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            exe = root / "editor.exe"
            scene = root / "level.gana-scene"
            exe.write_bytes(b"player")
            scene.write_text("scene", encoding="utf-8")
            output = root / "game.zip"
            package(exe, None, output, "windows", scene)
            verify(output)
            with zipfile.ZipFile(output) as archive:
                manifest = json.loads(archive.read("manifest.json"))
                self.assertEqual(manifest["entrypoint"], "bin/gana_player.exe")
                self.assertEqual(archive.read(manifest["scene"]), b"scene")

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
