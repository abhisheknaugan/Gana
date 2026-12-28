import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from inspect_scene_bytes import CHUNK, INLINE_LIMIT, inspect_scene


class SceneByteTests(unittest.TestCase):
    def test_bundle_reference_records_are_counted_without_opening_payloads(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "scene.gana-scene"
            data = b"gana-scene 61\nmesh-external 12 34\nterrain-external 56 78\n"
            path.write_bytes(data)
            result = inspect_scene(path)
        self.assertEqual(result["version"], 61)
        self.assertEqual(result["input_bytes"], len(data))
        self.assertEqual(result["category_bytes"]["external_mesh_references"], len(b"mesh-external 12 34\n"))
        self.assertEqual(result["category_bytes"]["external_terrain_references"], len(b"terrain-external 56 78\n"))

    def test_counts_lines_and_mesh_parts_without_decoding_large_payload(self):
        data = (b"gana-scene 54\r\nmesh 1 526f636b 1 1 1 1 0\n"
                b"m material\nx 256 256 " + b"a" * (CHUNK * 3) +
                b"\nv 00000000\nt 0 1 2\nterrain-mesh 3 47726f756e64\n"
                b"terrain 3 2 2 1 heights\nobject 1 0 1 526f636b\n"
                b"mesh 2 4772617373 0 0 0 0 0\nother data")
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "scene.gana-scene"
            path.write_bytes(data)
            result = inspect_scene(path, 1)
        self.assertEqual(result["input_bytes"], len(data))
        self.assertEqual(sum(result["category_bytes"].values()), len(data))
        self.assertEqual(result["above_legacy_threshold"], len(data) > INLINE_LIMIT)
        self.assertEqual(result["mesh_count"], 2)
        mesh = result["largest_meshes"][0]
        self.assertEqual(mesh["name"], "Rock")
        self.assertGreater(mesh["parts"]["textures"], CHUNK * 3)
        self.assertEqual(mesh["parts"]["vertices"], len(b"v 00000000\n"))

    def test_bad_header_and_top_are_rejected(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "bad"
            for data in (b"", b"gana-scene 999\n", b"gana-bundle 1\n"):
                path.write_bytes(data)
                with self.assertRaises(ValueError):
                    inspect_scene(path)
            with self.assertRaises(ValueError):
                inspect_scene(path, 0)

    def test_cli_reports_over_limit_without_modifying_input(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "scene"
            data = b"gana-scene 53\nvisual-ui " + b"a" * (INLINE_LIMIT + 1)
            path.write_bytes(data)
            command = [sys.executable, str(Path(__file__).with_name("inspect_scene_bytes.py")), str(path)]
            result = json.loads(subprocess.check_output(command, text=True))
            self.assertTrue(result["above_legacy_threshold"])
            self.assertEqual(path.stat().st_size, len(data))


if __name__ == "__main__":
    unittest.main()
