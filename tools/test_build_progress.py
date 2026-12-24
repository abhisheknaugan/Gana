import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import xml.etree.ElementTree as ET
from collections import Counter
from html.parser import HTMLParser

import build_progress as progress
import progress_graphics as graphics


class ProgressTests(unittest.TestCase):
    def test_catalog_reads_shared_evidence_once(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "code.rs").write_text("first second", encoding="utf-8")
            group = {"id": "core", "name": "Core", "reference": "code.rs",
                     "features": [{"name": "Feature", "checks": [
                         {"name": symbol, "status": "done", "evidence": "code.rs#" + symbol}
                         for symbol in ("first", "second")
                     ]}]}
            original = Path.read_text
            reads = []
            def read(path, **kwargs):
                reads.append(path)
                return original(path, **kwargs)
            with patch.object(Path, "read_text", read):
                progress.validate_groups([group], root)
            self.assertEqual(reads, [(root / "code.rs").resolve()])

    def test_catalog_validation_rejects_malformed_data(self):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "code.rs").write_text("symbol", encoding="utf-8")
            check = {"name": "check", "status": "done", "evidence": "code.rs#symbol"}
            group = {"id": "core", "name": "Core", "reference": "code.rs",
                     "features": [{"name": "Feature", "checks": [check]}]}
            progress.validate_groups([group], root)
            for bad in (None, {}, [None], [{**group, "id": []}], [group, group],
                        [{**group, "reference": "../missing"}]):
                with self.assertRaises(ValueError):
                    progress.validate_groups(bad, root)
            check["evidence"] = "../outside#symbol"
            with self.assertRaises(ValueError):
                progress.validate_groups([group], root)
            check["evidence"] = "code.rs#missing"
            with self.assertRaises(ValueError):
                progress.validate_groups([group], root)
        with self.assertRaisesRegex(ValueError, "Duplicate"):
            json.loads('{"id":"a","id":"b"}', object_pairs_hook=progress.unique_keys)

    def test_evidence_urls_encode_paths_and_text(self):
        url = progress.evidence_url("docs/a b.md#C++ & Rust")
        self.assertTrue(url.endswith("/docs/a%20b.md#:~:text=C%2B%2B%20%26%20Rust"))
        with self.assertRaises(ValueError):
            progress.evidence_url("docs/a.md")

    def test_summary_uses_exact_catalog_counts(self):
        class ProgressParser(HTMLParser):
            def __init__(self):
                super().__init__()
                self.bars = []

            def handle_starttag(self, tag, attrs):
                if tag == "progress":
                    self.bars.append(dict(attrs))

        groups = progress.load_groups()
        done, count, _ = graphics.totals(groups)
        parser = ProgressParser()
        parser.feed(progress.render(groups))
        self.assertEqual(len(parser.bars), 1)
        self.assertEqual(int(parser.bars[0]["value"]), done)
        self.assertEqual(int(parser.bars[0]["max"]), count)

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
            self.assertIsNotNone(link.find("s:path", ns))
        ET.fromstring(graphics.badges(groups))

    def test_square_cells_fill_each_tile(self):
        for count in range(1, 101):
            side, owners = graphics.tile_cells(count)
            self.assertEqual(len(owners), side)
            self.assertTrue(all(len(row) == side for row in owners))
            self.assertEqual({owner for row in owners for owner in row}, set(range(count)))
            areas = Counter(owner for row in owners for owner in row)
            self.assertEqual(len(set(areas.values())), 1)

    def test_map_cell_colors_match_catalog(self):
        groups = progress.load_groups()
        root = ET.fromstring(graphics.feature_map(groups))
        ns = {"s": "http://www.w3.org/2000/svg"}
        links = {a.attrib["href"]: a for a in root.findall(".//s:a", ns)}
        for group in groups:
            for i, (_, check) in enumerate(graphics.checks(group)):
                path = links[f'#{group["id"]}-{i}'].find("s:path", ns)
                self.assertTrue(path.attrib["d"])
                self.assertEqual(path.attrib["fill"], graphics.COLORS[check["status"]])



if __name__ == "__main__":
    unittest.main()
