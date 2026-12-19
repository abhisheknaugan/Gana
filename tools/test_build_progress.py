import unittest
import xml.etree.ElementTree as ET

import build_progress as progress
import progress_graphics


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

    def test_graphics_are_valid_and_cover_features(self):
        groups = progress.load_groups()
        features = [f for g in groups for f in g["features"]]
        badge = ET.fromstring(progress_graphics.badges(groups, progress.percent(features)))
        self.assertTrue(badge.tag.endswith("svg"))
        graphic = ET.fromstring(progress_graphics.feature_map(groups, progress.percent))
        titles = graphic.findall(".//{http://www.w3.org/2000/svg}title")
        self.assertEqual(len(titles), len(groups) + len(features))


if __name__ == "__main__":
    unittest.main()
