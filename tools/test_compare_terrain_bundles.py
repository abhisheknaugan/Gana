import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from compare_terrain_bundles import compare, compare_seams
from terrain_bundle_audit import fingerprint
from terrain_channel_comparison import compare_channels


class TerrainComparisonTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.before = self.root / "before"
        self.before.mkdir()
        data = b"gana-terrain 1\nterrain 1 2 2 1 rle 0000000400000000\n"
        digest = fingerprint(data)
        (self.before / f"terrain-1-{digest}.gana-terrain").write_bytes(data)
        (self.before / "scene.gana-scene").write_text(
            f"gana-scene 54\nterrain-external 1 {digest}\nobject 7 0 1 61 0 0 0 0 0 0 1 1 1\n",
            encoding="utf-8",
        )
        self.after = self.root / "after"
        shutil.copytree(self.before, self.after)

    def test_identical_and_placement_changes(self):
        same = compare(self.before, self.after)
        self.assertFalse(any(same["terrain_revisions"].values()))
        self.assertFalse(any(same["terrain_placements"].values()))
        manifest = self.after / "scene.gana-scene"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace("61 0 0 0", "61 2 0 0"),
                            encoding="utf-8")
        result = compare(self.before, self.after)
        self.assertEqual(result["terrain_placements"]["changed"][0]["id"], 7)
        self.assertEqual(result["terrain_placements"]["changed"][0]["after"]["transform"][0], 2.0)
        script = Path(__file__).with_name("compare_terrain_bundles.py")
        run = subprocess.run([sys.executable, str(script), str(self.before), str(self.after), "--fail-on-change"],
                             capture_output=True, text=True, check=False)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertEqual(json.loads(run.stdout)["terrain_placements"]["changed"][0]["id"], 7)

    def test_revision_and_retained_storage_changes(self):
        manifest = self.after / "scene.gana-scene"
        old = next(self.after.glob("*.gana-terrain"))
        old_digest = old.name.split("-")[2].split(".")[0]
        data = old.read_bytes().replace(b"00000000\n", b"3f800000\n")
        digest = fingerprint(data)
        (self.after / f"terrain-1-{digest}.gana-terrain").write_bytes(data)
        manifest.write_text(manifest.read_text(encoding="utf-8").replace(old_digest, str(digest)), encoding="utf-8")
        result = compare(self.before, self.after)
        self.assertEqual(result["terrain_revisions"]["changed"][0]["id"], 1)
        self.assertEqual(result["retained_bytes_delta"], old.stat().st_size)

    def revise(self, data):
        manifest = self.after / "scene.gana-scene"
        old = next(self.after.glob("*.gana-terrain"))
        old_digest = old.name.split("-")[2].split(".")[0]
        digest = fingerprint(data)
        (self.after / f"terrain-1-{digest}.gana-terrain").write_bytes(data)
        manifest.write_text(manifest.read_text(encoding="utf-8").replace(old_digest, str(digest)), encoding="utf-8")

    def test_channel_comparison_counts_height_and_paint_changes(self):
        data = (b"gana-terrain 1\nterrain 1 2 2 1 3f800000000000000000000000000000 "
                b"paint 00ff0000ff000000ff000000ff000000 layers 1 0 1 1 112233ff\n")
        self.revise(data)
        result = compare_channels(self.before, self.after)["revised"][0]
        self.assertFalse(result["grid_changed"])
        self.assertTrue(result["layers_changed"])
        self.assertEqual(result["height_samples_changed"], 1)
        self.assertEqual(result["max_height_delta"], 1)
        self.assertEqual(result["paint_samples_changed"], 1)
        script = Path(__file__).with_name("compare_terrain_bundles.py")
        run = subprocess.run([sys.executable, str(script), str(self.before), str(self.after), "--channels"],
                             capture_output=True, text=True)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertEqual(json.loads(run.stdout)["channels"]["revised"][0], result)

    def test_channel_comparison_does_not_pair_different_grids(self):
        self.revise(b"gana-terrain 1\nterrain 1 3 2 1 rle 0000000600000000\n")
        result = compare_channels(self.before, self.after)["revised"][0]
        self.assertTrue(result["grid_changed"])
        self.assertIsNone(result["height_samples_changed"])
        self.assertIsNone(result["paint_samples_changed"])

    def test_channel_comparison_rejects_invalid_revised_data(self):
        self.revise(b"gana-terrain 1\nterrain 1 2 2 1 rle 000000047fc00000\n")
        with self.assertRaisesRegex(ValueError, "height"):
            compare_channels(self.before, self.after)

    def test_rejects_corrupt_bundle(self):
        next(self.after.glob("*.gana-terrain")).write_bytes(b"broken")
        with self.assertRaisesRegex(ValueError, "fingerprint"):
            compare(self.before, self.after)

    def test_seam_regression_reports_new_gaps_and_cli_status(self):
        for directory, x in ((self.before, 1), (self.after, 3)):
            manifest = directory / "scene.gana-scene"
            with manifest.open("a", encoding="utf-8") as stream:
                stream.write(f"object 8 0 1 62 {x} 0 0 0 0 0 1 1 1\n")
        result = compare_seams(self.before, self.after, paint=True, normals=True)
        self.assertEqual(result["before"]["missing_cells"], 0)
        self.assertEqual(result["after"]["missing_cells"], 2)
        self.assertIn("edge_connected_groups", result["increased"])
        script = Path(__file__).with_name("compare_terrain_bundles.py")
        run = subprocess.run([sys.executable, str(script), str(self.before), str(self.after),
                              "--seams", "--paint", "--normals", "--fail-on-regression"],
                             capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertIn("missing_cells", json.loads(run.stdout)["seams"]["increased"])


if __name__ == "__main__":
    unittest.main()
