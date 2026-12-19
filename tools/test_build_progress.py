import json
import unittest
import xml.etree.ElementTree as ET

import build_progress as progress
import progress_graphics as graphics


class ProgressTests(unittest.TestCase):
    def test_counts_use_only_complete_checks(self):
        items = [("feature", {"status": s}) for s in ("done", "todo", "todo")]
        self.assertEqual(progress.percent(items), 33.3)
        self.assertEqual(progress.percent([]), 0)

    def test_dashboard_covers_every_check(self):
        groups = progress.load_groups()
        page = progress.render(groups)
        for group in groups:
            for index, (_, check) in enumerate(graphics.checks(group)):
                self.assertEqual(page.count(f'id="{group["id"]}-{index}"'), 1)
                self.assertIn(f'href="#{group["id"]}-{index}"', page)

    def test_svg_has_one_tile_per_check(self):
        groups = progress.load_groups()
        root = ET.fromstring(graphics.feature_map(groups))
        ns = {"s": "http://www.w3.org/2000/svg"}
        links = root.findall(".//s:a", ns)
        self.assertEqual(len(links), sum(len(graphics.checks(g)) for g in groups))
        self.assertEqual(len({a.attrib["href"] for a in links}), len(links))
        for link in links:
            self.assertIsNotNone(link.find("s:title", ns))
            self.assertIsNotNone(link.find("s:rect", ns))
        ET.fromstring(graphics.badges(groups))

    def test_grid_has_no_extra_cells(self):
        for count in range(1, 100):
            cells = list(graphics.grid(count, 0, 0, 240, 130))
            self.assertEqual(len(cells), count)
            self.assertEqual([i for i, _ in cells], list(range(count)))
            self.assertTrue(all(w > 0 and h > 0 for _, (_, _, w, h) in cells))


if __name__ == "__main__":
    unittest.main()
