import json
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest.mock import patch
from pathlib import Path
from new_project import TEMPLATES, create_project, project_files, valid_package_name


class ProjectTests(unittest.TestCase):
    def test_all_templates_write_matching_project_files(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            engine = root / "engine space"
            for crate in ("gana_core", "gana_runtime"):
                manifest = engine / "crates" / crate / "Cargo.toml"
                manifest.parent.mkdir(parents=True)
                manifest.write_text("[package]", encoding="utf-8")
            for template in TEMPLATES:
                destination = root / template
                expected = project_files("demo", engine, template)
                create_project(destination, "demo", engine, template)
                for relative, content in expected.items():
                    self.assertEqual((destination / relative).read_text(encoding="utf-8"), content)
                cargo = tomllib.loads(expected["Cargo.toml"])
                self.assertTrue(
                    Path(cargo["dependencies"]["gana_runtime"]["path"]).samefile(
                        engine / "crates/gana_runtime"
                    )
                )

    def test_failed_write_cleans_only_new_project(self):
        engine = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as root:
            destination = Path(root) / "demo"
            original = Path.open
            def open_file(path, *args, **kwargs):
                if path.name == "README.md":
                    raise OSError("simulated write failure")
                return original(path, *args, **kwargs)
            with patch.object(Path, "open", open_file):
                with self.assertRaisesRegex(OSError, "simulated"):
                    create_project(destination, "demo", engine, "scene")
            self.assertFalse(destination.exists())

    def test_cli_lists_templates_and_dry_run_writes_nothing(self):
        script = Path(__file__).with_name("new_project.py")
        result = subprocess.check_output([sys.executable, str(script), "--list-templates"], text=True)
        self.assertIn("localized_ui", result.splitlines())
        description = subprocess.check_output(
            [sys.executable, str(script), "--describe-template", "localized_ui"], text=True)
        self.assertIn("locale", description)
        with tempfile.TemporaryDirectory() as root:
            destination = Path(root) / "demo"
            command = [sys.executable, str(script), str(destination), "--name", "demo",
                       "--template", "scene", "--dry-run"]
            report = json.loads(subprocess.check_output(command, text=True))
            self.assertIn("src/main.rs", report["files"])
            self.assertFalse(destination.exists())
            destination.mkdir()
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)

    def test_project_files_are_valid_without_writing(self):
        engine = Path(__file__).resolve().parents[1]
        files = project_files("demo", engine, "scene")
        cargo = tomllib.loads(files["Cargo.toml"])
        self.assertEqual(cargo["package"]["name"], "demo")
        self.assertEqual(Path(cargo["dependencies"]["gana_core"]["path"]), engine / "crates/gana_core")
        self.assertIn("Scene::default", files["src/main.rs"])
        self.assertIn("Template: scene", files["README.md"])
        with self.assertRaises(ValueError):
            project_files("demo", engine, "missing")

    def test_package_names_reject_rust_keywords(self):
        for name in ("fn", "async", "self", "type", "gen", "a-b", "", "../bad"):
            self.assertFalse(valid_package_name(name), name)
        self.assertTrue(valid_package_name("my_game_2"))

    def test_package_names_reject_windows_device_names(self):
        for name in ("con", "prn", "aux", "nul", "com1", "lpt9"):
            self.assertFalse(valid_package_name(name), name)
        self.assertTrue(valid_package_name("com10_game"))

    def test_localized_ui_template_connects_scene_graph_and_catalog(self):
        engine = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as root:
            destination = Path(root) / "localized"
            create_project(destination, "localized", engine, "localized_ui")
            source = (destination / "src/main.rs").read_text(encoding="utf-8")
            self.assertIn('NodeKind::SetLocale(locale_id("fr")?)', source)
            self.assertIn("NodeKind::UiClick(2)", source)
            self.assertIn("PlaySession::new", source)
            self.assertIn("localization_catalog: Some", source)

    def test_creates_standalone_project_without_overwriting(self):
        engine = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory() as root:
            destination = Path(root) / "demo"
            create_project(destination, "demo", engine, "simulation")
            self.assertIn("gana_runtime", (destination / "Cargo.toml").read_text(encoding="utf-8"))
            self.assertIn("FixedClock", (destination / "src/main.rs").read_text(encoding="utf-8"))
            with self.assertRaises(FileExistsError):
                create_project(destination, "demo", engine, "scene")

    def test_rejects_invalid_name_before_creating_files(self):
        with tempfile.TemporaryDirectory() as root:
            destination = Path(root) / "bad"
            with self.assertRaises(ValueError):
                create_project(destination, "../bad", Path(root), "scene")
            self.assertFalse(destination.exists())


if __name__ == "__main__":
    unittest.main()
