import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from compare_scene_bytes import compare_scenes


class SceneComparisonTests(unittest.TestCase):
    def test_reports_added_removed_and_changed_meshes(self):
        with tempfile.TemporaryDirectory() as root:
            before, after = (Path(root) / name for name in ("before", "after"))
            before.write_bytes(b"gana-scene 53\nmesh 1 41\nv 1\nmesh 2 42\nx 1234\n")
            after.write_bytes(b"gana-scene 54\nmesh 1 41\nv 123456\nmesh 3 43\nx 123456789\n")
            result = compare_scenes(before, after)
            self.assertEqual(result["delta_bytes"], after.stat().st_size - before.stat().st_size)
            self.assertEqual(sum(result["category_deltas"].values()), result["delta_bytes"])
            statuses = {change["id"]: change["status"] for change in result["largest_mesh_changes"]}
            self.assertEqual(statuses, {"1": "changed", "2": "removed", "3": "added"})
            script = Path(__file__).with_name("compare_scene_bytes.py")
            output = subprocess.check_output([sys.executable, str(script), str(before), str(after),
                                              "--top", "1"], text=True)
            self.assertEqual(len(json.loads(output)["largest_mesh_changes"]), 1)

    def test_rejects_duplicate_mesh_ids(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "scene"
            path.write_bytes(b"gana-scene 53\nmesh 1 41\nmesh 1 42\n")
            with self.assertRaisesRegex(ValueError, "duplicate"):
                compare_scenes(path, path)

    def test_identical_scenes_have_no_changes(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "scene"
            path.write_bytes(b"gana-scene 53\nmesh 1 41\nv 0\n")
            result = compare_scenes(path, path)
            self.assertEqual(result["delta_bytes"], 0)
            self.assertEqual(result["mesh_change_count"], 0)


if __name__ == "__main__":
    unittest.main()
