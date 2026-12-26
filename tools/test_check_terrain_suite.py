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
            {"name": "x", "path": "bundle", "validate_channels": 1},
            {"name": "x", "path": "bundle", "unknown": 1},
        ):
            self.write_suite([bundle])
            with self.assertRaises(ValueError):
                load_suite(self.suite)
        self.suite.write_text('{"bundles":[],"bundles":[]}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            load_suite(self.suite)

    def test_channel_validation_checks_content_even_with_valid_fingerprint(self):
        bundle = self.root / "bundle"
        manifest = bundle / "scene.gana-scene"
        original = manifest.read_text(encoding="utf-8")
        for record in (
            "terrain 1 2 2 1 rle 0000000400000000 paint-rle 0000000400000000",
            "terrain 1 2 2 1 rle 000000047fc00000",
            "terrain 1 2 2 1 rle 0000000400000000 layers 1 0 1 1 invalid",
        ):
            data = f"gana-terrain 1\n{record}\n".encode()
            digest = fingerprint(data)
            (bundle / f"terrain-1-{digest}.gana-terrain").write_bytes(data)
            manifest.write_text(f"gana-scene 54\nterrain-external 1 {digest}\n"
                                + original.splitlines()[-1] + "\n", encoding="utf-8")
            self.write_suite([{"name": "test", "path": "bundle", "validate_channels": True}])
            self.assertTrue(check_suite(self.suite)[0]["failures"], record)
            self.write_suite([{"name": "test", "path": "bundle"}])
            self.assertFalse(check_suite(self.suite)[0]["failures"], record)
            script = Path(__file__).with_name("check_terrain_bundle.py")
            result = subprocess.run([sys.executable, str(script), str(bundle), "--channels"],
                                    capture_output=True, text=True)
            self.assertEqual(result.returncode, 2, result.stdout)

    def test_validated_channels_report_sample_count(self):
        self.write_suite([{"name": "valid", "path": "bundle", "validate_channels": True}])
        result = check_suite(self.suite)[0]
        self.assertEqual(result["channels"], {"documents": 1, "samples": 4})
        self.assertFalse(result["failures"])
        script = Path(__file__).with_name("check_terrain_bundle.py")
        run = subprocess.run([sys.executable, str(script), str(self.root / "bundle"),
                              "--channels", "--json"], capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(json.loads(run.stdout)["channels"]["samples"], 4)

    def test_document_and_sample_budgets_count_unique_active_documents(self):
        manifest = self.root / "bundle" / "scene.gana-scene"
        with manifest.open("a", encoding="utf-8") as stream:
            stream.write("object 2 0 1 62 2 0 0 0 0 0 1 1 1\n")
        self.write_suite([
            {"name": "exact", "path": "bundle", "max_samples": 4, "max_documents": 1},
            {"name": "over", "path": "bundle", "max_samples": 3, "max_documents": 0},
        ])
        exact, over = check_suite(self.suite)
        self.assertEqual((exact["samples"], exact["documents"]), (4, 1))
        self.assertFalse(exact["failures"])
        self.assertEqual(len(over["failures"]), 2)
        for key in ("max_samples", "max_documents"):
            self.write_suite([{"name": "bad", "path": "bundle", key: True}])
            with self.assertRaises(ValueError):
                load_suite(self.suite)

if __name__ == "__main__":
    unittest.main()
