import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

from terrain_bundle_audit import audit_bundle, fingerprint
from terrain_bundle_seams import inspect_seams


def bits(value):
    return struct.pack(">f", value).hex()


class TerrainBundleAuditTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def bundle(self, mismatch=False, rle=False):
        heights = [[0.0] * 9, [0.0] * 9]
        if mismatch:
            heights[1][3] = 2.0
        refs = []
        for mesh, values in enumerate(heights, 1):
            if rle and len(set(values)) == 1:
                encoded = f"rle {len(values):08x}{bits(values[0])}"
            else:
                encoded = "".join(map(bits, values))
            data = f"gana-terrain 1\nterrain {mesh} 3 3 1 {encoded}\n".encode()
            digest = fingerprint(data)
            (self.root / f"terrain-{mesh}-{digest}.gana-terrain").write_bytes(data)
            refs.append(f"terrain-external {mesh} {digest}")
        manifest = "\n".join([
            "gana-scene 54", *refs,
            "object 1 0 1 61 -1 0 0 0 0 0 1 1 1",
            "object 2 0 2 62 1 0 0 0 0 0 1 1 1", "",
        ])
        (self.root / "scene.gana-scene").write_text(manifest, encoding="utf-8")

    def test_fingerprint_and_realistic_border_comparison(self):
        self.assertEqual(fingerprint(b"hello"), 0xA430D84680AABD0B)
        self.bundle(mismatch=True, rle=True)
        result = inspect_seams(self.root)
        self.assertEqual(result, {
            "shared_samples": 3, "mismatched_samples": 1,
            "max_height_difference": 2.0, "affected_objects": [1, 2],
            "bounding_cells": 8, "missing_cells": 0, "edge_connected_groups": [[1, 2]],
        })
        self.assertEqual(inspect_seams(self.root, [1])["shared_samples"], 0)

    def test_audit_counts_retained_and_rejects_corruption(self):
        self.bundle()
        (self.root / "terrain-8-9.gana-terrain").write_bytes(b"old")
        (self.root / "notes.txt").write_bytes(b"notes")
        audit = audit_bundle(self.root)
        self.assertEqual(len(audit.terrains), 2)
        self.assertEqual((audit.retained_documents, audit.retained_bytes, audit.other_entries), (1, 3, 1))
        (self.root / audit.terrains[0].filename).write_bytes(b"corrupt")
        with self.assertRaisesRegex(ValueError, "fingerprint"):
            audit_bundle(self.root)

    def test_audits_all_external_terrain_scene_versions(self):
        self.bundle()
        manifest = self.root / "scene.gana-scene"
        original = manifest.read_text(encoding="utf-8")
        for version in (54, 56, 58, 60):
            manifest.write_text(original.replace("gana-scene 54", f"gana-scene {version}"), encoding="utf-8")
            self.assertEqual(len(audit_bundle(self.root).terrains), 2)

    def test_rejects_duplicate_references_and_invalid_selection(self):
        self.bundle()
        manifest = self.root / "scene.gana-scene"
        text = manifest.read_text(encoding="utf-8")
        ref = next(line for line in text.splitlines() if line.startswith("terrain-external"))
        manifest.write_text(text + ref + "\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            audit_bundle(self.root)
        manifest.write_text(text, encoding="utf-8")
        for selection in ([1, 1], [99]):
            with self.assertRaises(ValueError):
                inspect_seams(self.root, selection)
        manifest.write_text(text.replace("1 0 1 61", "1 5 1 61"), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "unparented"):
            inspect_seams(self.root)

    def test_cli_exit_codes_and_read_only_behavior(self):
        self.bundle(mismatch=True)
        before = {p.name: p.read_bytes() for p in self.root.iterdir()}
        script = Path(__file__).with_name("check_terrain_bundle.py")
        result = subprocess.run([sys.executable, str(script), str(self.root), "--seams", "--json"],
                                capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(json.loads(result.stdout)["seams"]["mismatched_samples"], 1)
        self.assertEqual(before, {p.name: p.read_bytes() for p in self.root.iterdir()})
        (self.root / "scene.gana-scene").write_text("gana-scene 53\n", encoding="utf-8")
        result = subprocess.run([sys.executable, str(script), str(self.root)], capture_output=True, check=False)
        self.assertEqual(result.returncode, 2)

    def test_rejects_invalid_runs_and_nonfinite_heights(self):
        from terrain_bundle_seams import decode_heights
        self.bundle(rle=True)
        entry = audit_bundle(self.root).terrains[0]
        for encoded in ("rle 00000000" + bits(0), "rle 0000000a" + bits(0),
                        "rle 00000009" + bits(float("nan")), "00000000"):
            data = f"gana-terrain 1\nterrain 1 3 3 1 {encoded}\n".encode()
            with self.assertRaises(ValueError):
                decode_heights(data, entry)

    def test_reports_gaps_and_edge_connected_components_without_rasterizing(self):
        self.bundle()
        manifest = self.root / "scene.gana-scene"
        with manifest.open("a", encoding="utf-8") as stream:
            stream.write("object 3 0 1 63 -1 0 2 0 0 0 1 1 1\n")
            stream.write("object 4 0 1 64 100000 0 0 0 0 0 1 1 1\n")
        report = inspect_seams(self.root)
        self.assertEqual(report["edge_connected_groups"], [[1, 2, 3], [4]])
        self.assertGreater(report["missing_cells"], 0)
        script = Path(__file__).with_name("check_terrain_bundle.py")
        result = subprocess.run([sys.executable, str(script), str(self.root), "--seams", "--require-rectangle"],
                                capture_output=True, check=False)
        self.assertEqual(result.returncode, 1)

    def test_reports_world_locations_and_caps_findings(self):
        self.bundle(mismatch=True)
        result = inspect_seams(self.root, max_findings=1)
        self.assertEqual(result["findings"][0]["world_xz"], [0.0, 0.0])
        self.assertEqual(result["findings"][0]["heights"], [
            {"object": 1, "height": 0.0}, {"object": 2, "height": 2.0},
        ])
        self.assertFalse(result["findings_truncated"])
        with self.assertRaises(ValueError):
            inspect_seams(self.root, max_findings=1001)

    def test_paint_seams_and_invalid_weights(self):
        from terrain_bundle_seams import decode_paint
        self.bundle()
        entry = audit_bundle(self.root).terrains[1]
        path = self.root / entry.filename
        original = path.read_bytes()
        weights = [bytes((255, 0, 0, 0))] * 9
        weights[3] = bytes((0, 255, 0, 0))
        data = original.rstrip(b"\n") + b" paint " + b"".join(weights).hex().encode() + b"\n"
        digest = fingerprint(data)
        (self.root / f"terrain-2-{digest}.gana-terrain").write_bytes(data)
        manifest = self.root / "scene.gana-scene"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace(str(entry.fingerprint), str(digest)),
                            encoding="utf-8")
        report = inspect_seams(self.root, max_findings=1, include_paint=True)
        self.assertEqual(report["mismatched_samples"], 0)
        self.assertEqual(report["paint"]["mismatched_samples"], 1)
        self.assertEqual(report["paint"]["findings"][0]["world_xz"], [0.0, 0.0])
        script = Path(__file__).with_name("check_terrain_bundle.py")
        run = subprocess.run([sys.executable, str(script), str(self.root), "--seams", "--paint"],
                             capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        self.assertEqual(decode_paint(original, entry), bytes((255, 0, 0, 0)) * 9)
        rle = original.rstrip(b"\n") + b" paint-rle 00000009ff000000\n"
        self.assertEqual(decode_paint(rle, entry), bytes((255, 0, 0, 0)) * 9)
        for bad in (b"paint-rle 0000000aff000000", b"paint-rle 0000000900000000",
                    b"paint 00"):
            with self.assertRaises(ValueError):
                decode_paint(original.rstrip(b"\n") + b" " + bad + b"\n", entry)

    def test_paint_rejects_incompatible_layer_maps(self):
        self.bundle()
        entry = audit_bundle(self.root).terrains[1]
        path = self.root / entry.filename
        data = path.read_bytes().rstrip(b"\n") + b" tiling 2 layers 1 0 1 1 112233ff\n"
        digest = fingerprint(data)
        (self.root / f"terrain-2-{digest}.gana-terrain").write_bytes(data)
        manifest = self.root / "scene.gana-scene"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace(str(entry.fingerprint), str(digest)),
                            encoding="utf-8")
        self.assertEqual(inspect_seams(self.root)["mismatched_samples"], 0)
        with self.assertRaisesRegex(ValueError, "different layer maps"):
            inspect_seams(self.root, include_paint=True)

    def test_layer_signatures_validate_and_ignore_record_order(self):
        from terrain_bundle_layers import layer_signature
        prefix = b"gana-terrain 1\nterrain 1 2 2 1 rle 0000000400000000 "
        first = prefix + b"tiling 2 layers 2 0 1 1 112233ff 2 1 1 445566ff normal-layers 1 0 1 1 8080ffff\n"
        second = prefix + b"tiling 2 normal-layers 1 0 1 1 8080ffff layers 2 2 1 1 445566ff 0 1 1 112233ff\n"
        self.assertEqual(layer_signature(first), layer_signature(second))
        self.assertNotEqual(layer_signature(first), layer_signature(first.replace(b"tiling 2", b"tiling 3")))
        for bad in (b"layers 1 4 1 1 112233ff", b"layers 2 0 1 1 112233ff 0 1 1 112233ff",
                    b"layers 1 0 1 1 zzzzzzzz", b"tiling 0", b"layers 1 0 257 1 00"):
            with self.assertRaises(ValueError):
                layer_signature(prefix + bad + b"\n")

    def test_normal_estimates_detect_border_slope_changes(self):
        from terrain_bundle_seams import normal_angle, surface_normal, Tile
        from array import array
        a = Tile(1, 1, (0, 0), 3, 3, 1, array("f", [0, 1, 2] * 3))
        b = Tile(2, 2, (2, 0), 3, 3, 1, array("f", [2, 3, 4] * 3))
        self.assertAlmostEqual(normal_angle(surface_normal(a, 5), surface_normal(b, 3)), 0)
        self.bundle()
        entry = audit_bundle(self.root).terrains[1]
        original = (self.root / entry.filename).read_bytes()
        heights = b"".join(bits(v).encode() for v in [0, 1, 2] * 3)
        data = original.replace(bits(0).encode() * 9, heights)
        digest = fingerprint(data)
        (self.root / f"terrain-2-{digest}.gana-terrain").write_bytes(data)
        manifest = self.root / "scene.gana-scene"
        manifest.write_text(manifest.read_text(encoding="utf-8").replace(str(entry.fingerprint), str(digest)),
                            encoding="utf-8")
        report = inspect_seams(self.root, max_findings=2, include_normals=True, normal_tolerance=1)
        self.assertEqual(report["mismatched_samples"], 0)
        self.assertEqual(report["normals"]["mismatched_samples"], 3)
        self.assertAlmostEqual(report["normals"]["max_angle_degrees"], 45)
        self.assertTrue(report["normals"]["findings_truncated"])
        self.assertEqual(inspect_seams(self.root, include_normals=True, normal_tolerance=46)["normals"]["mismatched_samples"], 0)
        script = Path(__file__).with_name("check_terrain_bundle.py")
        run = subprocess.run([sys.executable, str(script), str(self.root), "--seams", "--normals"],
                             capture_output=True, text=True)
        self.assertEqual(run.returncode, 1, run.stderr)
        with self.assertRaises(ValueError):
            inspect_seams(self.root, include_normals=True, normal_tolerance=float("nan"))


if __name__ == "__main__":
    unittest.main()
