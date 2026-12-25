import hashlib
import json
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

from generate_terrain_fixture import Q, plan, sample, write_fixture


class TerrainFixtureTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)

    def test_deterministic_16bit_pgm_and_metadata(self):
        args = (19, 13, 9, 16, 2.0, (-20, 120), 42, "ridge")
        first = write_fixture(self.root / "a.pgm", *args)
        second = write_fixture(self.root / "b.pgm", *args)
        data = (self.root / "a.pgm").read_bytes()
        self.assertEqual(data, (self.root / "b.pgm").read_bytes())
        self.assertEqual(first, second)
        self.assertEqual(first["sha256"], hashlib.sha256(data).hexdigest())
        self.assertEqual(first["bytes"], len(data))
        self.assertEqual(first["tiles"], 6)
        self.assertEqual(first["bundle_samples"], 21 * 14)
        header, pixels = data.split(b"65535\n", 1)
        self.assertIn(b"#gana-spacing 2", header)
        self.assertEqual(len(pixels), 19 * 13 * 2)
        self.assertEqual(struct.unpack(">H", pixels[:2])[0], sample("ridge", 0, 0, 19, 13, 42))
        with self.assertRaises(FileExistsError):
            write_fixture(self.root / "a.pgm", *args)
        self.assertEqual((self.root / "a.pgm").read_bytes(), data)

    def test_patterns_and_eight_bit_encoding(self):
        for kind in ("ridge", "basin", "saddle", "steps"):
            for z in range(11):
                for x in range(11):
                    self.assertTrue(0 <= sample(kind, x, z, 11, 11, 1) <= Q)
            path = self.root / f"{kind}.pgm"
            info = write_fixture(path, 11, 11, 11, 8, 1, (0, 100), 1, kind)
            pixels = path.read_bytes().split(b"255\n", 1)[1]
            self.assertEqual(len(pixels), 121)
            self.assertEqual(info["tiles"], 1)
        self.assertEqual(sample("basin", 5, 5, 11, 11, 1), 0)
        self.assertNotEqual(sample("ridge", 3, 4, 11, 11, 1), sample("ridge", 3, 4, 11, 11, 2))

    def test_rejects_invalid_plans_and_reports_bundle_budget(self):
        args = (257, 257, 257, 16, 1, (0, 100), 1, "ridge")
        self.assertTrue(plan(*args)[1]["fits_bundle_budget"])
        self.assertFalse(plan(4097, 4097, *args[2:])[1]["fits_bundle_budget"])
        for bad in ((20, 20, 2, *args[3:]), (10, 10, 9, 16, float("nan"), *args[5:]),
                    (10, 10, 9, 16, 1, (1, 1.000000001), 1, "ridge")):
            with self.assertRaises(ValueError):
                plan(*bad)

    def test_dry_run_creates_nothing(self):
        script = Path(__file__).with_name("generate_terrain_fixture.py")
        path = self.root / "out.pgm"
        run = subprocess.run([sys.executable, str(script), str(path), "--dry-run"],
                             capture_output=True, text=True, check=False)
        self.assertEqual(run.returncode, 0, run.stderr)
        self.assertTrue(json.loads(run.stdout)["fits_bundle_budget"])
        self.assertFalse(path.exists())


if __name__ == "__main__":
    unittest.main()
