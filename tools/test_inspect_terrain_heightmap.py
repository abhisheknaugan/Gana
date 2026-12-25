import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

from generate_terrain_fixture import write_fixture
from inspect_terrain_heightmap import decode_pgm, inspect


class HeightmapInspectionTests(unittest.TestCase):
    def test_generated_fixtures_match_budget_and_digest(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "fixture.pgm"
            generated = write_fixture(path, 19, 13, 9, 16, 2, (-20, 120), 42, "ridge")
            report = inspect(path.read_bytes(), 9)
            for key in ("tiles", "bundle_samples", "fits_bundle_budget", "sha256", "width", "depth"):
                self.assertEqual(report[key], generated[key])
            self.assertEqual(report["height_range"], (-20.0, 120.0))

    def test_binary_whitespace_and_big_endian_samples(self):
        data = b"P5\r\n# comment\r\n2 2\r\n65535\r\n" + struct.pack(">4H", 0x0A20, 0, 65535, 1234)
        width, depth, maximum, _, _, pixels, heights = decode_pgm(data)
        self.assertEqual((width, depth, maximum), (2, 2, 65535))
        self.assertEqual(list(pixels), [0x0A20, 0, 65535, 1234])
        self.assertEqual(heights, (0.0, 100.0))
        self.assertEqual(decode_pgm(b"P5\n2 2\n255\n" + bytes([10, 32, 0, 255]))[5][0], 10)

    def test_rejects_invalid_data_and_reports_boundary_steps(self):
        for data in (b"P2\n2 2\n255\n0000", b"P5\n2 2\n255\nabc",
                     b"P5\n2 2\n10\n" + bytes([0, 1, 2, 11]),
                     b"P5\n#gana-spacing nan\n2 2\n255\n0000"):
            with self.assertRaises(ValueError):
                decode_pgm(data)
        data = b"P5\n#gana-height-range 0 255\n5 2\n255\n" + bytes([0, 0, 10, 10, 10] * 2)
        report = inspect(data, 3)
        self.assertEqual(report["max_height_step_at_tile_boundary"], 10)
        self.assertEqual(report["tiles"], 2)

    def test_cli_budget_status(self):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "fixture.pgm"
            write_fixture(path, 33, 33, 257, 8, 1, (0, 100), 1, "steps")
            script = Path(__file__).with_name("inspect_terrain_heightmap.py")
            run = subprocess.run([sys.executable, str(script), str(path), "--tile-side", "2", "--require-budget"],
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, 1, run.stderr)
            self.assertFalse(json.loads(run.stdout)["fits_bundle_budget"])


if __name__ == "__main__":
    unittest.main()
