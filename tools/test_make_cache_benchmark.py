import json
from pathlib import Path
import tempfile
import unittest

from make_cache_benchmark import generate


class CacheFixtureTests(unittest.TestCase):
    def test_generates_valid_reproducible_inputs_without_overwriting(self):
        with tempfile.TemporaryDirectory() as root:
            first, second = Path(root) / "first", Path(root) / "second"
            generate(first)
            generate(second)
            self.assertEqual(sorted(p.name for p in first.iterdir()),
                             sorted(p.name for p in second.iterdir()))
            for path in first.iterdir():
                self.assertEqual(path.read_bytes(), (second / path.name).read_bytes())
            grid = json.loads((first / "grid.gltf").read_text(encoding="utf-8"))
            self.assertEqual(grid["buffers"][0]["byteLength"], (first / "grid.bin").stat().st_size)
            self.assertTrue((first / "texture.png").read_bytes().startswith(b"\x89PNG"))
            sentinel = first / "grid.bin"
            sentinel.write_bytes(b"keep")
            with self.assertRaises(FileExistsError):
                generate(first)
            self.assertEqual(sentinel.read_bytes(), b"keep")


if __name__ == "__main__":
    unittest.main()
