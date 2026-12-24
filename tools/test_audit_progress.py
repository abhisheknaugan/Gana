import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from audit_progress import audit


class AuditTests(unittest.TestCase):
    def test_counts_and_evidence_lines(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "code.rs").write_text("first\nsecond\n", encoding="utf-8")
            groups = [{"id": "core", "features": [{"name": "Feature", "checks": [
                {"name": "a", "status": "done", "evidence": "code.rs#second"},
                {"name": "b", "status": "todo"}
            ]}]}]
            report = audit(groups, root, details=True)
            self.assertEqual((report["verified"], report["open"]), (1, 1))
            self.assertEqual(report["groups"][0]["checks"][0]["evidence"]["line"], 2)
            groups[0]["features"][0]["checks"][0]["evidence"] = "../outside#x"
            with self.assertRaises(ValueError):
                audit(groups, root, details=True)

    def test_unknown_group_is_an_error(self):
        script = Path(__file__).with_name("audit_progress.py")
        result = subprocess.run([sys.executable, str(script), "--group", "missing"], capture_output=True)
        self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
