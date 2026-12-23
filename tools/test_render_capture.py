import struct
import tempfile
import unittest
from pathlib import Path

from render_capture import read_pfm, read_ppm


class CaptureTests(unittest.TestCase):
    def read(self, data, reader=read_pfm):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "capture"
            path.write_bytes(data)
            return reader(path)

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
