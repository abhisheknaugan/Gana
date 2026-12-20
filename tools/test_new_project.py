import tempfile
import unittest
from pathlib import Path
from new_project import create_project


class ProjectTests(unittest.TestCase):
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
