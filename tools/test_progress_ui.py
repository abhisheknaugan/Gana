"""Run dashboard interaction tests when Node.js is installed."""
from pathlib import Path
import shutil
import subprocess
import unittest


class ProgressUiTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "Node.js is not installed")
    def test_dashboard_interactions(self):
        script = Path(__file__).with_suffix(".cjs")
        result = subprocess.run(["node", "--test", str(script)], capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
