import subprocess
import sys
import tempfile
import json
import os
import stat
import unittest
import zipfile
from pathlib import Path

from package_game import compare_packages, inspect_package, package, safe_name, unpack_package, validate_path_set, verify


class PackageTests(unittest.TestCase):
    def test_reproducible_archive_check(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            exe = root / "game.exe"
            exe.write_bytes(b"game")
            first, second, third = (root / name for name in ("a.zip", "b.zip", "c.zip"))
            package(exe, None, first, "windows")
            package(exe, None, second, "windows")
            script = Path(__file__).with_name("package_game.py")
            command = [sys.executable, str(script), "compare", str(first), str(second),
                       "--require-identical"]
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0)
            self.assertTrue(json.loads(result.stdout)["archive_identical"])
            exe.write_bytes(b"changed")
            package(exe, None, third, "windows")
            command[4] = str(third)
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            self.assertFalse(json.loads(result.stdout)["archive_identical"])

    def test_portable_unicode_and_reserved_names(self):
        for name in ("assets/CON .txt", "assets/LPT².txt"):
            with self.assertRaises(ValueError):
                safe_name(name)
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            validate_path_set(["assets/café", "assets/café"])
        with self.assertRaisesRegex(ValueError, "casing"):
            validate_path_set(["assets/café/a", "assets/café/b"])

    def test_rejects_ambiguous_layout_and_directory_casing(self):
        with self.assertRaisesRegex(ValueError, "casing"):
            validate_path_set(["assets/Tree/a", "assets/tree/b"])
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "empty.zip"
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr("manifest.json", '{"format":1,"platform":"windows","files":{}}')
            with self.assertRaisesRegex(ValueError, "layout"):
                verify(path)

    def test_compare_verified_releases(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            exe, assets = root / "game.exe", root / "assets"
            exe.write_bytes(b"v1")
            assets.mkdir()
            (assets / "old").write_bytes(b"old")
            first, second = root / "a.zip", root / "b.zip"
            package(exe, assets, first, "windows")
            exe.write_bytes(b"v2")
            (assets / "old").unlink()
            (assets / "new").write_bytes(b"new")
            package(exe, assets, second, "windows")
            result = compare_packages(first, second)
            self.assertEqual(result["added"], ["assets/new"])
            self.assertEqual(result["removed"], ["assets/old"])
            self.assertEqual(result["changed"], ["bin/game.exe"])
            self.assertEqual(result["metadata_changed"], {})
            command = [sys.executable, str(Path(__file__).with_name("package_game.py")), "compare", str(first), str(second)]
            self.assertEqual(json.loads(subprocess.check_output(command)), result)

    def test_rejects_special_files_and_truncated_names(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "bad.zip"
            with zipfile.ZipFile(path, "w") as archive:
                info = zipfile.ZipInfo("assets/fifo")
                info.external_attr = (stat.S_IFIFO | 0o644) << 16
                archive.writestr(info, "x")
                archive.writestr("manifest.json", "{}")
            with self.assertRaisesRegex(ValueError, "regular files"):
                verify(path)
            with zipfile.ZipFile(path, "w") as archive:
                archive.writestr("assets/aXb", "x")
                archive.writestr("manifest.json", "{}")
            path.write_bytes(path.read_bytes().replace(b"assets/aXb", b"assets/a\x00b"))
            with self.assertRaisesRegex(ValueError, "Invalid package path"):
                verify(path)

    def test_unpack_verified_package_to_new_directory(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            exe, output, target = root / "game.exe", root / "game.zip", root / "unpacked"
            exe.write_bytes(b"game")
            package(exe, None, output, "windows")
            unpack_package(output, target)
            self.assertEqual((target / "bin/game.exe").read_bytes(), b"game")
            self.assertTrue((target / "manifest.json").is_file())
            with self.assertRaises(FileExistsError):
                unpack_package(output, target)
            broken = root / "broken.zip"
            with zipfile.ZipFile(broken, "w") as archive:
                archive.writestr("../escape", "bad")
            with self.assertRaises(ValueError):
                unpack_package(broken, root / "bad")
            self.assertFalse((root / "bad").exists())

    @unittest.skipUnless(os.name == "posix", "POSIX executable permissions")
    def test_unpack_restores_only_binary_execute_permissions(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            executable = root / "game"
            executable.write_bytes(b"game")
            assets = root / "assets"
            assets.mkdir()
            (assets / "data").write_bytes(b"data")
            output, target = root / "game.zip", root / "unpacked"
            package(executable, assets, output, "linux")
            unpack_package(output, target)
            self.assertEqual(stat.S_IMODE((target / "bin/game").stat().st_mode), 0o755)
            self.assertFalse((target / "assets/data").stat().st_mode & 0o111)

    def test_inspect_verifies_and_reports_contents(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            exe, output = root / "game.exe", root / "game.zip"
            exe.write_bytes(b"game")
            package(exe, None, output, "windows")
            report = inspect_package(output)
            self.assertEqual(report["total_bytes"], 4)
            self.assertEqual(report["file_count"], 1)
            command = [sys.executable, str(Path(__file__).with_name("package_game.py")), "inspect", str(output)]
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(json.loads(result.stdout), report)
            output.write_bytes(b"invalid")
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)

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
        for name in ("../x", "/x", "a\\b", "a//b", "C:/x", "a/NUL.txt", "a/end.", "a/\x00b"):
            with self.assertRaises(ValueError):
                safe_name(name)

    def test_verification_rejects_duplicate_keys_and_symlinks(self):
        with tempfile.TemporaryDirectory() as root:
            output = Path(root) / "bad.zip"
            with zipfile.ZipFile(output, "w") as archive:
                archive.writestr("manifest.json", '{"format":1,"format":1,"platform":"windows","files":{}}')
            with self.assertRaisesRegex(ValueError, "Duplicate manifest key"):
                verify(output)
            with zipfile.ZipFile(output, "w") as archive:
                link = zipfile.ZipInfo("assets/link")
                link.external_attr = (stat.S_IFLNK | 0o777) << 16
                archive.writestr(link, "target")
                archive.writestr("manifest.json", "{}")
            with self.assertRaisesRegex(ValueError, "regular files"):
                verify(output)
            with zipfile.ZipFile(output, "w") as archive:
                archive.writestr("assets/A.bin", "a")
                archive.writestr("assets/a.bin", "b")
                archive.writestr("manifest.json", "{}")
            with self.assertRaisesRegex(ValueError, "Invalid package entries"):
                verify(output)

    def test_windows_names_and_file_directory_conflicts(self):
        for name in ('assets/a?.bin', 'assets/COM¹.txt', 'assets/CONOUT$', 'assets/a|b'):
            with self.assertRaises(ValueError):
                safe_name(name)
        with self.assertRaisesRegex(ValueError, 'conflicts'):
            validate_path_set(['assets/tree', 'assets/tree/leaf'])
        validate_path_set(['assets/tree/a', 'assets/tree/b'])

    def test_package_rejects_case_collisions(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            executable = root / "game.exe"
            executable.write_bytes(b"game")
            assets = root / "assets"
            assets.mkdir()
            (assets / "A.bin").write_bytes(b"a")
            (assets / "a.bin").write_bytes(b"b")
            if len(list(assets.iterdir())) != 2:
                self.skipTest("Filesystem is case insensitive")
            with self.assertRaisesRegex(ValueError, "Duplicate package path"):
                package(executable, assets, root / "game.zip", "windows")


if __name__ == "__main__":
    unittest.main()
