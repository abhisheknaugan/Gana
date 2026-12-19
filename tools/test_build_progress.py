import unittest

import build_progress as progress


class ProgressTests(unittest.TestCase):
    def test_weights(self):
        features = [{"status": s} for s in ("done", "partial", "planned")]
        self.assertEqual(progress.percent(features), 50)

    def test_dashboard_covers_checklist(self):
        groups = progress.load_groups()
        page = progress.render(groups)
        self.assertEqual(page.count('class="cell '), sum(len(g["features"]) for g in groups))
        for group in groups:
            self.assertIn(group["name"], page)


if __name__ == "__main__":
    unittest.main()
