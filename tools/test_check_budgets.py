import json
import tempfile
import unittest
from pathlib import Path

from check_budgets import check_budget, read_budget


class BudgetTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.profile = {
            "machine": "test", "workload": {"side": 2}, "minimum_runs": 3,
            "metrics": {"time": {"limit": 10, "unit": "ms", "direction": "lower"}},
        }

    def sample(self, value, workload=None, unit="ms"):
        path = self.root / f"sample-{len(list(self.root.iterdir()))}.json"
        path.write_text(json.dumps({"workload": workload or {"side": 2}, "metrics": {
            "time": {"value": value, "unit": unit, "direction": "lower"}
        }}), encoding="utf-8-sig")
        return path

    def test_median_ignores_one_slow_run(self):
        samples = [self.sample(x) for x in (8, 9, 100)]
        self.assertEqual(check_budget(self.profile, "test", samples), [("time", 9, 10, "ms", False)])
        samples = [self.sample(x) for x in (11, 12, 1)]
        self.assertTrue(check_budget(self.profile, "test", samples)[0][-1])

    def test_rejects_wrong_machine_workload_and_sample_count(self):
        samples = [self.sample(1) for _ in range(3)]
        with self.assertRaises(ValueError):
            check_budget(self.profile, "other", samples)
        with self.assertRaises(ValueError):
            check_budget(self.profile, "test", samples[:2])
        samples[0] = self.sample(1, {"side": 3})
        with self.assertRaises(ValueError):
            check_budget(self.profile, "test", samples)

    def test_rejects_invalid_metrics(self):
        samples = [self.sample(1) for _ in range(3)]
        for bad in (self.sample(float("nan")), self.sample(1, unit="s")):
            with self.assertRaises(ValueError):
                check_budget(self.profile, "test", [bad, *samples[1:]])

    def test_rejects_duplicate_aggregated_or_mislabeled_runs(self):
        paths = [self.sample(i) for i in (1, 2, 3)]
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            check_budget(self.profile, "test", [paths[0], paths[0], paths[1]])
        for key, value in (("machine", "other"), ("sample_count", 3)):
            data = json.loads(paths[0].read_text(encoding="utf-8-sig"))
            data[key] = value
            paths[0].write_text(json.dumps(data), encoding="utf-8")
            with self.assertRaises(ValueError):
                check_budget(self.profile, "test", paths)
            del data[key]
            paths[0].write_text(json.dumps(data), encoding="utf-8")

    def test_reads_real_profile(self):
        path = Path(__file__).resolve().parents[1] / "benchmarks/windows-ryzen7900x-world.json"
        self.assertEqual(read_budget(path)["minimum_runs"], 3)

    def test_rejects_duplicate_keys_in_profiles_and_samples(self):
        profile = self.root / "profile.json"
        profile.write_text('{"machine":"a","machine":"b"}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate JSON key"):
            read_budget(profile)
        paths = [self.sample(1) for _ in range(3)]
        paths[0].write_text('{"workload":{},"workload":{}}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Duplicate JSON key"):
            check_budget(self.profile, "test", paths)


if __name__ == "__main__":
    unittest.main()
