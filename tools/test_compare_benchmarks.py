import json
import tempfile
import unittest
from pathlib import Path

from compare_benchmarks import compare, read_metrics


class BenchmarkComparisonTests(unittest.TestCase):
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
