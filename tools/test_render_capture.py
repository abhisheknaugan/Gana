from array import array
import json
import subprocess
import sys
import struct
import tempfile
import unittest
from pathlib import Path

from render_capture import Capture, compare_captures, compare_displays, read_pfm, read_ppm, tone_map_srgb, write_error_map, write_reference, write_pfm


class CaptureTests(unittest.TestCase):
    def test_cli_outputs_require_explicit_overwrite(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            hdr, display, output = (root / name for name in ("a.pfm", "b.ppm", "out.ppm"))
            write_pfm(hdr, Capture(1, 1, array("f", [0, 0, 0])))
            write_reference(display, read_pfm(hdr))
            output.write_bytes(b"keep")
            tools = Path(__file__).parent
            commands = [
                [sys.executable, str(tools / "make_render_reference.py"), str(hdr), str(output)],
                [sys.executable, str(tools / "render_capture.py"), str(hdr), str(display),
                 "--heatmap", str(output)],
            ]
            for command in commands:
                output.write_bytes(b"keep")
                self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)
                self.assertEqual(output.read_bytes(), b"keep")
                self.assertEqual(subprocess.run(command + ["--overwrite"], capture_output=True).returncode, 0)
                self.assertTrue(output.read_bytes().startswith(b"P6"))

    def test_rejects_unbounded_header_comments(self):
        for reader, magic in ((read_pfm, b"PF"), (read_ppm, b"P6")):
            with self.assertRaisesRegex(ValueError, "oversized"):
                self.read(magic + b"\n" + (b"#" + b"x" * 1022 + b"\n") * 65
                          + b"1 1\n255\nabc", reader)

    def read(self, data, reader=read_pfm):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "capture"
            path.write_bytes(data)
            return reader(path)

    def test_reference_cli(self):
        with tempfile.TemporaryDirectory() as directory:
            hdr, display = (Path(directory) / name for name in ("input.pfm", "output.ppm"))
            write_pfm(hdr, Capture(1, 1, array("f", [0.1, 0.2, 1])))
            command = [sys.executable, str(Path(__file__).with_name("make_render_reference.py")), str(hdr)]
            self.assertEqual(subprocess.run(command + [str(display)], capture_output=True).returncode, 0)
            self.assertLessEqual(compare_captures(read_pfm(hdr), read_ppm(display))["max_error"], 0.5 / 255 + 1e-7)
            self.assertEqual(subprocess.run(command + [str(hdr)], capture_output=True).returncode, 2)
            self.assertEqual(subprocess.run(command + [str(display), "--exposure", "nan"], capture_output=True).returncode, 2)

    def test_generated_fixture_pairs(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "fixtures"
            command = [sys.executable, str(Path(__file__).with_name("generate_render_fixtures.py")),
                       str(output), "--width", "16", "--height", "8"]
            result = subprocess.run(command, capture_output=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            for name in ("ramp", "colors", "checker"):
                hdr = read_pfm(output / (name + ".pfm"))
                display = read_ppm(output / (name + ".ppm"))
                self.assertEqual((hdr.width, hdr.height), (16, 8))
                self.assertLessEqual(compare_captures(hdr, display)["max_error"], 0.5 / 255 + 1e-7)
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)

    def test_pfm_round_trip(self):
        image = Capture(1, 2, array("f", [1, 2, 3, 4, 5, 6]))
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "test.pfm"
            write_pfm(path, image)
            self.assertEqual(read_pfm(path), image)
            before = path.read_bytes()
            image.rgb[0] = float("nan")
            with self.assertRaises(ValueError):
                write_pfm(path, image)
            self.assertEqual(path.read_bytes(), before)

    def test_display_cli_and_heatmap(self):
        with tempfile.TemporaryDirectory() as directory:
            a, b, heat = (Path(directory) / name for name in ("a.ppm", "b.ppm", "heat.ppm"))
            a.write_bytes(b"P6\n1 1\n255\n" + bytes([255, 0, 0]))
            b.write_bytes(b"P6\n1 1\n255\n" + bytes([0, 0, 0]))
            command = [sys.executable, str(Path(__file__).with_name("render_capture.py")), str(a), str(b), "--display-reference"]
            result = subprocess.run(command + ["--heatmap", str(heat)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0)
            self.assertAlmostEqual(json.loads(result.stdout)["rmse"], (1 / 3) ** 0.5)
            self.assertEqual(list(read_ppm(heat).rgb), [1, 1, 1])
            result = subprocess.run(command + ["--exposure", "1"], capture_output=True)
            self.assertEqual(result.returncode, 2)

    def test_display_comparison_does_not_tone_map(self):
        reference = Capture(2, 1, array("f", [0, 0, 0, 1, 1, 1]))
        candidate = Capture(2, 1, array("f", [0, 0, 0, 1, 1, 1]))
        self.assertEqual(compare_displays(reference, candidate)["rmse"], 0)
        candidate.rgb[3] = 0
        self.assertEqual(compare_displays(reference, candidate, (1, 0, 1, 1))["mae"], 1 / 3)
        reference.rgb[0] = float("nan")
        with self.assertRaises(ValueError):
            compare_displays(reference, candidate)

    def test_reference_round_trip(self):
        hdr = Capture(2, 1, array("f", [0, 0.1, 1, 2, 4, 0]))
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "reference.ppm"
            write_reference(path, hdr, 1)
            display = read_ppm(path)
            self.assertLessEqual(compare_captures(hdr, display, 1)["max_error"], 0.5 / 255 + 1e-7)
            with self.assertRaises(ValueError):
                write_reference(path, Capture(2, 1, array("f", [0])))
            self.assertEqual(read_ppm(path).width, 2)

    def test_compare_captures(self):
        hdr = Capture(1, 1, array("f", [0, 0, 0]))
        display = Capture(1, 1, array("f", [0, 0, 1]))
        result = compare_captures(hdr, display)
        self.assertAlmostEqual(result["mae"], 1 / 3)
        self.assertAlmostEqual(result["rmse"], (1 / 3) ** 0.5)
        self.assertEqual(result["max_error"], 1)
        with self.assertRaises(ValueError):
            compare_captures(hdr, Capture(2, 1, display.rgb))
        with self.assertRaises(ValueError):
            compare_captures(hdr, Capture(1, 1, array("f", [0, 0, float("nan")])))

    def test_comparison_region(self):
        hdr = Capture(2, 1, array("f", [0] * 6))
        display = Capture(2, 1, array("f", [0, 0, 0, 1, 1, 1]))
        self.assertEqual(compare_captures(hdr, display, region=(0, 0, 1, 1))["rmse"], 0)
        self.assertEqual(compare_captures(hdr, display, region=(1, 0, 1, 1))["rmse"], 1)
        for region in [(1, 0, 2, 1), (-1, 0, 1, 1), (0, 0, 0, 1), (0, 0, 1.0, 1)]:
            with self.assertRaises(ValueError):
                compare_captures(hdr, display, region=region)

    def test_error_map(self):
        hdr = Capture(2, 1, array("f", [0] * 6))
        display = Capture(2, 1, array("f", [0, 0, 0, 0, 1, 0]))
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "error.ppm"
            write_error_map(path, hdr, display)
            self.assertEqual(path.read_bytes(), b"P6\n2 1\n255\n" + bytes([0, 0, 0, 255, 255, 255]))

    def test_cli_threshold_and_input_protection(self):
        with tempfile.TemporaryDirectory() as directory:
            hdr = Path(directory) / "a.pfm"
            display = Path(directory) / "b.ppm"
            hdr.write_bytes(b"PF\n1 1\n-1\n" + struct.pack("<3f", 0, 0, 0))
            display.write_bytes(b"P6\n1 1\n255\n" + bytes([255, 255, 255]))
            command = [sys.executable, str(Path(__file__).with_name("render_capture.py")), str(hdr), str(display)]
            result = subprocess.run(command + ["--max-rmse", "0.5"], capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            self.assertEqual(json.loads(result.stdout)["rmse"], 1)
            result = subprocess.run(command + ["--heatmap", str(hdr)], capture_output=True, text=True)
            self.assertEqual(result.returncode, 2)
            self.assertTrue(hdr.read_bytes().startswith(b"PF"))

    def test_tone_mapping_exposure_and_highlights(self):
        rgb = tone_map_srgb((0, 0.001, 0.4), 1)
        self.assertEqual(rgb[0], 0)
        self.assertAlmostEqual(rgb[1], 0.02584)
        self.assertAlmostEqual(rgb[2], 1.055 * 0.8 ** (1 / 2.4) - 0.055)
        white = tone_map_srgb((4, 4, 4))
        self.assertTrue(0.99 < white[0] <= 1)
        self.assertEqual(white[0], white[2])
        for color, exposure in [((-1, 0, 0), 0), ((float("inf"), 0, 0), 0), ((1, 1, 1), 9)]:
            with self.assertRaises(ValueError):
                tone_map_srgb(color, exposure)

    def test_ppm_preserves_binary_whitespace_and_hash(self):
        image = self.read(b"P6\n1 1\n255\n" + bytes([10, 32, 35]), read_ppm)
        self.assertEqual((image.width, image.height), (1, 1))
        self.assertAlmostEqual(image.rgb[2], 35 / 255, places=6)
        for data in [b"P3\n1 1\n255\nabc", b"P6\n1 1\n65535\nabc", b"P6\n1 1\n255\nabcd"]:
            with self.assertRaises(ValueError):
                self.read(data, read_ppm)

    def test_pfm_endianness_scale_and_row_order(self):
        for scale, endian in [("-2", "<"), ("2", ">")]:
            header = f"PF\n# capture\n1 2\n{scale}\n".encode()
            payload = struct.pack(endian + "6f", 1, 2, 3, 4, 5, 6)
            image = self.read(header + payload)
            self.assertEqual((image.width, image.height), (1, 2))
            self.assertEqual(list(image.rgb), [8, 10, 12, 2, 4, 6])

    def test_pfm_rejects_invalid_payload_and_dimensions(self):
        for data in [b"PF\n0 1\n-1\n", b"PF\n999999999 2\n-1\n",
                     b"PF\n1 1\n0\n", b"PF\n1 1\n-1\nshort",
                     b"PF\n1 1\n-1\n" + struct.pack("<3f", float("nan"), 0, 0)]:
            with self.subTest(data=data[:24]), self.assertRaises(ValueError):
                self.read(data)


if __name__ == "__main__":
    unittest.main()
