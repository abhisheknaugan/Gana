import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

from compare_benchmarks import check_workload, compare, read_metrics, workload_signature


class BenchmarkComparisonTests(unittest.TestCase):
    def test_json_report_preserves_regression_exit_code(self):
        with tempfile.TemporaryDirectory() as root:
            paths = [Path(root) / (str(i) + ".json") for i in range(2)]
            for path, value in zip(paths, (10, 12)):
                path.write_text(json.dumps({"workload": {"size": 1}, "metrics": {
                    "time": {"value": value, "unit": "ms", "direction": "lower"}
                }}), encoding="utf-8")
            command = [sys.executable, str(Path(__file__).with_name("compare_benchmarks.py")),
                       *map(str, paths), "--json"]
            result = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(result.returncode, 1)
            report = json.loads(result.stdout)
            self.assertTrue(report["regression"])
            self.assertEqual(report["metrics"][0]["candidate"], 12)

    def test_directions_and_tolerance(self):
        baseline = {"time": (100, "ms", "lower"), "rate": (100, "fps", "higher")}
        candidate = {"time": (106, "ms", "lower"), "rate": (96, "fps", "higher")}
        results = {row[0]: row[-1] for row in compare(baseline, candidate)}
        self.assertEqual(results, {"time": True, "rate": False})

    def test_missing_or_changed_metrics_are_errors(self):
        with self.assertRaises(ValueError):
            compare({"a": (1, "ms", "lower")}, {})
        with self.assertRaises(ValueError):
            compare({"a": (1, "ms", "lower")}, {"a": (1, "s", "lower")})
        with self.assertRaises(ValueError):
            compare({}, {}, float("nan"))

    def test_reader_rejects_nonfinite_values(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "metrics.json"
            path.write_text(json.dumps({"metrics": {"time": {
                "value": float("nan"), "unit": "ms", "direction": "lower"
            }}}), encoding="utf-8")
            with self.assertRaises(ValueError):
                read_metrics(path)

    def test_readers_reject_duplicate_json_keys(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "metrics.json"
            path.write_text('{"workload":{"side":1,"side":2}}', encoding="utf-8")
            for reader in (lambda: read_metrics(path), lambda: check_workload(path, path)):
                with self.assertRaisesRegex(ValueError, "Duplicate JSON key"):
                    reader()

    def test_workload_must_match(self):
        with tempfile.TemporaryDirectory() as directory:
            first = Path(directory) / "first.json"
            second = Path(directory) / "second.json"
            first.write_text(json.dumps({"workload": {"side": 12}}), encoding="utf-8")
            second.write_text(json.dumps({"workload": {"side": 16}}), encoding="utf-8")
            with self.assertRaises(ValueError):
                check_workload(first, second)
            check_workload(first, first)

    def test_workload_signature_preserves_types_and_rejects_nonfinite(self):
        self.assertNotEqual(workload_signature({"size": True}), workload_signature({"size": 1}))
        self.assertEqual(workload_signature({"a": 1, "b": 2}), workload_signature({"b": 2, "a": 1}))
        for workload in ({}, {"size": float("nan")}, {"size": float("inf")}):
            with self.assertRaises(ValueError):
                workload_signature(workload)

    def test_machine_labels_must_match_when_present(self):
        with tempfile.TemporaryDirectory() as root:
            a, b = Path(root) / "a.json", Path(root) / "b.json"
            a.write_text(json.dumps({"workload": {"side": 1}, "machine": "a"}), encoding="utf-8")
            for machine in (None, "b", ""):
                data = {"workload": {"side": 1}}
                if machine is not None:
                    data["machine"] = machine
                b.write_text(json.dumps(data), encoding="utf-8")
                with self.assertRaises(ValueError):
                    check_workload(a, b)
            b.write_text(a.read_text(encoding="utf-8"), encoding="utf-8")
            check_workload(a, b)

    def test_workloads_are_required_and_windows_bom_is_supported(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "sample.json"
            path.write_text(json.dumps({"workload": {}, "metrics": {}}), encoding="utf-8")
            with self.assertRaises(ValueError):
                check_workload(path, path)
            data = {"workload": {"side": 2}, "metrics": {
                "time": {"value": 1, "unit": "ms", "direction": "lower"}
            }}
            path.write_text(json.dumps(data), encoding="utf-8-sig")
            check_workload(path, path)
            self.assertEqual(read_metrics(path)["time"], (1, "ms", "lower"))
