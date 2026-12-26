import json
import shutil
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

    def test_baseline_changes_and_growth_limits(self):
        bundle = self.root / "bundle"
        shutil.copytree(bundle, self.root / "baseline")
        manifest = bundle / "scene.gana-scene"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace("61 0 0 0", "61 2 0 0"),
                            encoding="utf-8")
        (bundle / "terrain-9-9.gana-terrain").write_bytes(b"old revision")
        self.write_suite([
            {"name": "changed", "path": "bundle", "baseline": "baseline", "compare_channels": True, "fail_on_change": True,
             "max_retained_growth_bytes": 0, "max_retained_documents": 0},
            {"name": "allowed", "path": "bundle", "baseline": "baseline",
             "max_referenced_growth_bytes": 0, "max_retained_growth_bytes": 12},
        ])
        changed, allowed = check_suite(self.suite)
        self.assertEqual(len(changed["failures"]), 3)
        self.assertEqual(changed["comparison"]["terrain_placements"]["changed"][0]["id"], 1)
        self.assertEqual(changed["channel_comparison"]["revised"], [])
        self.assertEqual(changed["retained_documents"], 1)
        self.assertFalse(allowed["failures"])

    def test_comparison_configuration_and_missing_baseline(self):
        for config in (
            {"fail_on_change": True}, {"baseline": "../outside"},
            {"baseline": "baseline", "max_retained_growth_bytes": -1},
            {"baseline": "baseline", "fail_on_change": 1},
        ):
            self.write_suite([{"name": "invalid", "path": "bundle", **config}])
            with self.assertRaises(ValueError):
                load_suite(self.suite)
        self.write_suite([{"name": "missing", "path": "bundle", "baseline": "missing"}])
        self.assertTrue(check_suite(self.suite)[0]["failures"])

    def test_baseline_seam_coverage_regression(self):
        bundle = self.root / "bundle"
        manifest = bundle / "scene.gana-scene"
        with manifest.open("a", encoding="utf-8") as stream:
            stream.write("object 2 0 1 62 1 0 0 0 0 0 1 1 1\n")
        shutil.copytree(bundle, self.root / "baseline")
        manifest.write_text(manifest.read_text(encoding="utf-8").replace("62 1 0 0", "62 3 0 0"),
                            encoding="utf-8")
        self.write_suite([{"name": "coverage", "path": "bundle", "baseline": "baseline",
                           "seams": True, "fail_on_seam_regression": True}])
        result = check_suite(self.suite)[0]
        self.assertIn("missing_cells", result["seam_comparison"]["increased"])
        self.assertIn("Terrain seam or coverage metrics regressed", result["failures"])
        for config in ({"fail_on_seam_regression": True},
                       {"baseline": "baseline", "fail_on_seam_regression": True}):
            self.write_suite([{"name": "invalid", "path": "bundle", **config}])
            with self.assertRaises(ValueError):
                load_suite(self.suite)

    def test_suite_includes_bounded_seam_findings(self):
        directory = self.root / "bundle"
        manifest = directory / "scene.gana-scene"
        data = b"gana-terrain 1\nterrain 2 2 2 1 rle 000000043f800000\n"
        digest = fingerprint(data)
        (directory / f"terrain-2-{digest}.gana-terrain").write_bytes(data)
        with manifest.open("a", encoding="utf-8") as stream:
            stream.write(f"terrain-external 2 {digest}\nobject 2 0 2 62 1 0 0 0 0 0 1 1 1\n")
        self.write_suite([{"name": "seams", "path": "bundle", "seams": True, "max_findings": 1}])
        result = check_suite(self.suite)[0]
        self.assertTrue(result["failures"])
        self.assertEqual(len(result["seams"]["findings"]), 1)
        self.assertTrue(result["seams"]["findings_truncated"])
        for config in ({"max_findings": 1}, {"seams": True, "max_findings": 1001},
                       {"seams": True, "max_findings": True}):
            self.write_suite([{"name": "bad", "path": "bundle", **config}])
            with self.assertRaises(ValueError):
                load_suite(self.suite)

if __name__ == "__main__":
    unittest.main()
