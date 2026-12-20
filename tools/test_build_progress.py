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

    def test_square_grid_has_no_extra_or_clipped_cells(self):
        for count in range(1, 101):
            cells = list(graphics.square_grid(count, 0, 0, 100))
            self.assertEqual(len(cells), count)
            self.assertEqual([i for i, _, _, _ in cells], list(range(count)))
            for _, x, y, size in cells:
                self.assertGreater(size, 0)
                self.assertTrue(0 <= x <= 100 - size)
                self.assertTrue(0 <= y <= 100 - size)
            for i, (_, x, y, size) in enumerate(cells):
                for _, a, b, other in cells[i+1:]:
                    self.assertTrue(x + size <= a or a + other <= x
                                    or y + size <= b or b + other <= y)

    def test_map_cell_colors_match_catalog(self):
        groups = progress.load_groups()
        root = ET.fromstring(graphics.feature_map(groups))
        ns = {"s": "http://www.w3.org/2000/svg"}
        links = {a.attrib["href"]: a for a in root.findall(".//s:a", ns)}
        for group in groups:
            for i, (_, check) in enumerate(graphics.checks(group)):
                rect = links[f'#{group["id"]}-{i}'].find("s:rect", ns)
                self.assertEqual(rect.attrib["width"], rect.attrib["height"])
                self.assertEqual(rect.attrib["fill"], graphics.COLORS[check["status"]])

    def test_sections_include_every_system_once(self):
        groups = progress.load_groups()
        ids = [g["id"] for _, members in graphics.sections(groups) for g in members]
        self.assertCountEqual(ids, [g["id"] for g in groups])
        self.assertEqual(len(ids), len(set(ids)))


if __name__ == "__main__":
    unittest.main()
