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

    def test_cells_fill_the_tile(self):
        for count in range(1, 101):
            cells = list(graphics.rectangles(count, 0, 0, 240, 130))
            self.assertEqual(len(cells), count)
            self.assertAlmostEqual(sum(w * h for _, _, _, w, h in cells), 240 * 130)
            for _, x, y, w, h in cells:
                self.assertGreater(w, 0)
                self.assertGreater(h, 0)
                self.assertLessEqual(x + w, 240.00001)
                self.assertLessEqual(y + h, 130.00001)

    def test_map_cell_colors_match_catalog(self):
        groups = progress.load_groups()
        root = ET.fromstring(graphics.feature_map(groups))
        ns = {"s": "http://www.w3.org/2000/svg"}
        links = {a.attrib["href"]: a for a in root.findall(".//s:a", ns)}
        for group in groups:
            for i, (_, check) in enumerate(graphics.checks(group)):
                rect = links[f'#{group["id"]}-{i}'].find("s:rect", ns)
                self.assertGreater(float(rect.attrib["width"]), 0)
                self.assertGreater(float(rect.attrib["height"]), 0)
                self.assertEqual(rect.attrib["fill"], graphics.COLORS[check["status"]])

    def test_treemap_covers_panel(self):
        weights = [56, 44, 32, 29]
        tiles = list(graphics.treemap(weights, 0, 0, 495, 280))
        self.assertEqual(len(tiles), len(weights))
        self.assertAlmostEqual(sum(w * h for _, _, _, w, h in tiles), 495 * 280)
        for _, x, y, w, h in tiles:
            self.assertGreater(w, 0)
            self.assertGreater(h, 0)
            self.assertLessEqual(x + w, 495.00001)
            self.assertLessEqual(y + h, 280.00001)


if __name__ == "__main__":
    unittest.main()
