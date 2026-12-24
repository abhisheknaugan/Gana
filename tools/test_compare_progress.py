import unittest

from compare_progress import compare_catalogs


def catalog(checks):
    return [{"id": "core", "features": [{"name": "Scene", "checks": [
        {"name": name, "status": status} for name, status in checks
    ]}]}]


class CompareProgressTests(unittest.TestCase):
    def test_explains_additions_removals_and_status_changes(self):
        before = catalog([("a", "todo"), ("b", "done")])
        after = catalog([("a", "done"), ("c", "todo")])
        result = compare_catalogs(before, after)
        self.assertEqual(result["before"], {"verified": 1, "total": 2})
        self.assertEqual(result["after"], {"verified": 1, "total": 2})
        self.assertEqual(result["added"][0]["check"], "c")
        self.assertEqual(result["removed"][0]["check"], "b")
        self.assertEqual(result["status_changed"][0]["before"], "todo")

    def test_rejects_ambiguous_checks(self):
        with self.assertRaises(ValueError):
            compare_catalogs(catalog([("a", "done"), ("a", "todo")]), catalog([("a", "done")]))
        with self.assertRaises(ValueError):
            compare_catalogs(catalog([("a", "unknown")]), catalog([("a", "done")]))


if __name__ == "__main__":
    unittest.main()
