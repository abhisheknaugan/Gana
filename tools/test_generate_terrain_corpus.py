import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from generate_terrain_corpus import KINDS, corpus_plan, create_corpus


class TerrainCorpusTests(unittest.TestCase):
    def test_reproducible_corpus_and_no_overwrite(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = Path(root) / "a", Path(root) / "b"
            args = (19, 13, 9, 16, 2, (-20, 120), 12)
            first = create_corpus(a, *args)
            second = create_corpus(b, *args)
            self.assertEqual(first, second)
            self.assertEqual([f["kind"] for f in first["fixtures"]], list(KINDS))
            self.assertEqual(json.loads((a / "terrain-corpus.json").read_text(encoding="utf-8")), first)
            for path in a.iterdir():
                self.assertEqual(path.read_bytes(), (b / path.name).read_bytes())
            with self.assertRaises(FileExistsError):
                create_corpus(a, *args)

    def test_invalid_plan_creates_nothing(self):
        with tempfile.TemporaryDirectory() as root:
            output = Path(root) / "new"
            with self.assertRaises(ValueError):
                create_corpus(output, 100, 100, 2, 16, 1, (0, 100), 1)
            self.assertFalse(output.exists())

    def test_dry_run(self):
        with tempfile.TemporaryDirectory() as root:
            output = Path(root) / "new"
            script = Path(__file__).with_name("generate_terrain_corpus.py")
            run = subprocess.run([sys.executable, str(script), str(output), "--dry-run"],
                                 capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertEqual(len(json.loads(run.stdout)["fixtures"]), 4)
            self.assertFalse(output.exists())
            self.assertEqual(len(corpus_plan(17, 17, 9, 8, 1, (0, 1), 0)), 4)


if __name__ == "__main__":
    unittest.main()
