import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from check_terrain_suite import check_suite, load_suite
from terrain_bundle_audit import fingerprint


class TerrainSuiteTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        bundle = self.root / "bundle"
        bundle.mkdir()
        data = b"gana-terrain 1\nterrain 1 2 2 1 rle 0000000400000000\n"
        digest = fingerprint(data)
        (bundle / f"terrain-1-{digest}.gana-terrain").write_bytes(data)
        (bundle / "scene.gana-scene").write_text(
            f"gana-scene 54\nterrain-external 1 {digest}\nobject 1 0 1 61 0 0 0 0 0 0 1 1 1\n",
            encoding="utf-8",
        )
        self.suite = self.root / "suite.json"

    def write_suite(self, bundles):
        self.suite.write_text(json.dumps({"bundles": bundles}), encoding="utf-8")

    def test_checks_all_bundles_and_byte_limits(self):
        self.write_suite([
            {"name": "valid", "path": "bundle", "seams": True, "paint": True,
             "normal_tolerance_degrees": 1, "require_rectangle": True},
            {"name": "over budget", "path": "bundle", "max_referenced_bytes": 1},
            {"name": "missing", "path": "missing"},
        ])
        results = check_suite(self.suite)
        self.assertEqual(results[0]["failures"], [])
        self.assertEqual(results[0]["seams"]["missing_cells"], 0)
        self.assertEqual(results[0]["seams"]["paint"]["mismatched_samples"], 0)
        self.assertEqual(results[0]["seams"]["normals"]["mismatched_samples"], 0)
        self.assertTrue(results[1]["failures"])
        self.assertTrue(results[2]["failures"])
        script = Path(__file__).with_name("check_terrain_suite.py")
        run = subprocess.run([sys.executable, str(script), str(self.suite)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertEqual(len(json.loads(run.stdout)), 3)

    def test_rejects_invalid_configuration(self):
        for bundle in (
            {"name": "x", "path": "../outside"},
            {"name": "x", "path": "bundle", "objects": [1]},
            {"name": "x", "path": "bundle", "paint": True},
            {"name": "x", "path": "bundle", "seams": True, "normal_tolerance_degrees": -1},
            {"name": "x", "path": "bundle", "seams": True, "objects": [1, 1]},
            {"name": "x", "path": "bundle", "max_referenced_bytes": True},
            {"name": "x", "path": "bundle", "unknown": 1},
        ):
            self.write_suite([bundle])
            with self.assertRaises(ValueError):
                load_suite(self.suite)
        self.suite.write_text('{"bundles":[],"bundles":[]}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            load_suite(self.suite)


if __name__ == "__main__":
    unittest.main()
