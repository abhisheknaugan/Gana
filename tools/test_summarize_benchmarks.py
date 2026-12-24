import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from summarize_benchmarks import summarize


class SummaryTests(unittest.TestCase):
    def test_rejects_duplicate_keys_in_samples(self):
        first, second = self.sample(0, 1), self.sample(1, 2)
        second.write_text('{"workload":{"side":1,"side":2}}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate JSON key"):
            summarize([first, second], "test")

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def sample(self, index, value, **overrides):
        data = {"workload": {"side": 2}, "metrics": {
            "time": {"value": value, "unit": "ms", "direction": "lower"}
        }, **overrides}
        path = self.root / f"{index}.json"
        path.write_text(json.dumps(data), encoding="utf-8-sig")
        return path

    def test_median_and_distribution(self):
        paths = [self.sample(i, value) for i, value in enumerate((8, 10, 100))]
        summary = summarize(paths, "test")
        self.assertEqual(summary["metrics"]["time"]["value"], 10)
        self.assertEqual(summary["distribution"]["time"]["median_absolute_deviation"], 2)
        self.assertEqual(summary["sample_count"], 3)
        command = [sys.executable, str(Path(__file__).with_name("summarize_benchmarks.py")),
                   "--machine", "test", *map(str, paths)]
        self.assertEqual(json.loads(subprocess.check_output(command)), summary)

    def test_rejects_mixed_or_duplicate_samples(self):
        first = self.sample(0, 1)
        for second in (first, self.sample(1, 1, workload={"side": 3}),
                       self.sample(2, 1, machine="other"),
                       self.sample(3, 1, metrics={"time": {"value": 1, "unit": "s", "direction": "lower"}})):
            with self.assertRaises(ValueError):
                summarize([first, second], "test")
        with self.assertRaises(ValueError):
            summarize([first], "test")


if __name__ == "__main__":
    unittest.main()
