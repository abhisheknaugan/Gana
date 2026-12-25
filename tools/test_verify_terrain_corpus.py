import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from generate_terrain_corpus import create_corpus
from verify_terrain_corpus import verify_corpus


class VerifyTerrainCorpusTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "corpus"
        create_corpus(self.root, 19, 13, 9, 16, 0.01, (-20, 120), 42)

    def test_verifies_and_recomputes_without_writing(self):
        before = {p.name: p.read_bytes() for p in self.root.iterdir()}
        result = verify_corpus(self.root, recompute=True)
        self.assertTrue(result["recomputed"])
        self.assertEqual(len(result["fixtures"]), 4)
        self.assertEqual(before, {p.name: p.read_bytes() for p in self.root.iterdir()})

    def test_detects_modified_data_even_if_manifest_hash_is_updated(self):
        path = self.root / "ridge.pgm"
        data = bytearray(path.read_bytes())
        data[-1] ^= 1
        path.write_bytes(data)
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            verify_corpus(self.root)
        manifest = self.root / "terrain-corpus.json"
        document = json.loads(manifest.read_text(encoding="utf-8"))
        document["fixtures"][0]["sha256"] = hashlib.sha256(data).hexdigest()
        manifest.write_text(json.dumps(document), encoding="utf-8")
        verify_corpus(self.root)
        with self.assertRaisesRegex(ValueError, "deterministic"):
            verify_corpus(self.root, recompute=True)

    def test_rejects_unexpected_files_and_path_changes(self):
        (self.root / "extra.pgm").write_bytes(b"extra")
        with self.assertRaisesRegex(ValueError, "unexpected"):
            verify_corpus(self.root)
        (self.root / "extra.pgm").unlink()
        manifest = self.root / "terrain-corpus.json"
        document = json.loads(manifest.read_text(encoding="utf-8"))
        document["fixtures"][0]["file"] = "../ridge.pgm"
        manifest.write_text(json.dumps(document), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "settings"):
            verify_corpus(self.root)
        script = Path(__file__).with_name("verify_terrain_corpus.py")
        run = subprocess.run([sys.executable, str(script), str(self.root)], capture_output=True, text=True)
        self.assertEqual(run.returncode, 1)


if __name__ == "__main__":
    unittest.main()
