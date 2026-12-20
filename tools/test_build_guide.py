import unittest
from html.parser import HTMLParser

import build_guide as guide


class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.links = []
        self.ids = set()

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.add(attrs["id"])
        if tag == "a" and "href" in attrs:
            self.links.append(attrs["href"])


class GuideTests(unittest.TestCase):
    def test_markdown_escapes_and_formats(self):
        page, sections = guide.markdown("# Title\n\n## Setup\n\n```sh\n<cmd>\n```\n\n| A | B |\n| --- | --- |\n| x | y |", "docs/guide.md")
        self.assertIn("&lt;cmd&gt;", page)
        self.assertIn("<table>", page)
        self.assertEqual(sections, [("setup", "Setup")])
        self.assertEqual(guide.link_target("architecture.md", "docs/guide.md"), "architecture.html")
        self.assertTrue(guide.link_target("../LICENSE", "docs/guide.md").endswith("/blob/main/LICENSE"))

    def test_documentation_navigation_and_anchors(self):
        pages = {}
        for name in guide.PAGES:
            parser = Links()
            parser.feed(guide.render(name))
            pages[name + ".html"] = parser
        for name, parser in pages.items():
            for link in parser.links:
                if link.startswith("#"):
                    self.assertIn(link[1:], parser.ids, (name, link))
                elif link.split("#")[0] in pages:
                    target, _, anchor = link.partition("#")
                    if anchor:
                        self.assertIn(anchor, pages[target].ids, (name, link))


if __name__ == "__main__":
    unittest.main()
