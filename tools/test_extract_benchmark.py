import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from extract_benchmark import extract


class ExtractTests(unittest.TestCase):
    def test_rejects_duplicate_keys_and_invalid_machine(self):
        with self.assertRaisesRegex(ValueError, "Duplicate JSON key"):
            extract('GANA_BENCH {"workload":{"size":1,"size":2}}')
        data = {"workload": {"size": 1}, "metrics": {
            "time": {"value": 1, "unit": "ms", "direction": "lower"}
        }, "machine": " test "}
        with self.assertRaisesRegex(ValueError, "machine"):
            extract("GANA_BENCH " + json.dumps(data))

    def test_output_requires_explicit_overwrite_and_cannot_replace_log(self):
        with tempfile.TemporaryDirectory() as root:
            log, output = Path(root) / "log", Path(root) / "output"
            data = {"workload": {"size": 1}, "metrics": {
                "time": {"value": 1, "unit": "ms", "direction": "lower"}
            }}
            log.write_text("GANA_BENCH " + json.dumps(data), encoding="utf-8")
            output.write_text("keep", encoding="utf-8")
            script = str(Path(__file__).with_name("extract_benchmark.py"))
            command = [sys.executable, script, str(log), str(output)]
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)
            self.assertEqual(output.read_text(encoding="utf-8"), "keep")
            self.assertEqual(subprocess.run(command + ["--overwrite"], capture_output=True).returncode, 0)
            self.assertNotEqual(subprocess.run(
                [sys.executable, script, str(log), str(log), "--overwrite"],
                capture_output=True).returncode, 0)

    def test_machine_label_and_invalid_workload(self):
        data = {"workload": {"size": 2}, "metrics": {
            "time": {"value": 1, "unit": "ms", "direction": "lower"}
        }}
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            log, output = root / "log.txt", root / "sample.json"
            log.write_text("GANA_BENCH " + json.dumps(data), encoding="utf-8")
            command = [sys.executable, str(Path(__file__).with_name("extract_benchmark.py")),
                       str(log), str(output), "--machine", "test"]
            self.assertEqual(subprocess.run(command, capture_output=True).returncode, 0)
            self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["machine"], "test")
            data["machine"] = "other"
            log.write_text("GANA_BENCH " + json.dumps(data), encoding="utf-8")
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0)
        data["workload"] = {"size": float("nan")}
        with self.assertRaises(ValueError):
            extract("GANA_BENCH " + json.dumps(data))

    def test_extracts_and_validates_a_single_record(self):
        data = {"workload": {"scene": "cubes"}, "metrics": {
            "frame": {"value": 2.5, "unit": "ms", "direction": "lower"}
        }}
        line = "GANA_BENCH " + json.dumps(data)
        self.assertEqual(extract("startup\n" + line + "\ndone"), data)
        for text in ("", line + "\n" + line, "GANA_BENCH {}",
                     line.replace("2.5", "NaN")):
            with self.assertRaises(ValueError):
                extract(text)


if __name__ == "__main__":
    unittest.main()
