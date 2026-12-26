import copy
from pathlib import Path
import tempfile
import unittest

import build_progress
import v1_tracking as v1


class V1TrackingTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.groups = build_progress.load_groups()
        cls.release, cls.routing = v1.load(cls.groups)

    def test_all_requirements_and_checklist_features_are_routed(self):
        self.assertEqual({r["id"] for r in self.release["requirements"]}, set(v1.scope_requirements()))
        for entry in self.release["requirements"]:
            self.assertTrue(v1.related_features(self.groups, self.routing, entry["id"]))
        for group in self.groups:
            self.assertEqual(set(self.routing[group["id"]]), {f["name"] for f in group["features"]})

    def test_stale_scope_and_missing_routes_fail(self):
        release = copy.deepcopy(self.release)
        release["scope_sha256"] = "stale"
        with self.assertRaisesRegex(ValueError, "scope changed"):
            v1.validate(release, self.routing, self.groups)
        routing = copy.deepcopy(self.routing)
        routing[self.groups[0]["id"]].pop(self.groups[0]["features"][0]["name"])
        with self.assertRaisesRegex(ValueError, "every feature"):
            v1.validate(self.release, routing, self.groups)

    def test_invalid_gate_and_unverified_evidence_fail(self):
        release = copy.deepcopy(self.release)
        gate = release["requirements"][0]["gates"][0]
        gate["status"] = "verified"
        with self.assertRaisesRegex(ValueError, "reproducible evidence"):
            v1.validate(release, self.routing, self.groups)
        gate["status"] = "open"
        gate["evidence"] = []
        with self.assertRaisesRegex(ValueError, "Unverified"):
            v1.validate(release, self.routing, self.groups)

    def test_open_gates_require_a_matching_review(self):
        release = copy.deepcopy(self.release)
        gate = release["requirements"][0]["gates"][0]
        gate["status"] = "open"
        gate.pop("review", None)
        with self.assertRaisesRegex(ValueError, "review reference"):
            v1.validate(release, self.routing, self.groups)
        gate["review"] = "docs/v1-readiness-review.md#v1-02"
        with self.assertRaisesRegex(ValueError, "Invalid review"):
            v1.validate(release, self.routing, self.groups)

    def test_verification_requires_all_targets_and_existing_reports(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "docs").mkdir()
            (root / "docs/v1-scope.md").write_text(
                (v1.ROOT / "docs/v1-scope.md").read_text(encoding="utf-8"), encoding="utf-8")
            (root / "docs/v1-readiness-review.md").write_text(
                (v1.ROOT / "docs/v1-readiness-review.md").read_text(encoding="utf-8"), encoding="utf-8")
            (root / "report.txt").write_text("Test results", encoding="utf-8")
            release = copy.deepcopy(self.release)
            entry = release["requirements"][0]
            entry["targets"] = ["windows-editor", "windows-runtime"]
            gate = entry["gates"][0]
            gate["status"] = "verified"
            record = {"path": "report.txt", "command": "test command",
                      "target": "windows-editor", "date": "2026-12-26"}
            gate["evidence"] = [record]
            with self.assertRaisesRegex(ValueError, "all declared targets"):
                v1.validate(release, self.routing, self.groups, root)
            gate["evidence"].append({**record, "target": "windows-runtime"})
            v1.validate(release, self.routing, self.groups, root)
            gate["evidence"][1]["path"] = "../report.txt"
            with self.assertRaisesRegex(ValueError, "Missing or external"):
                v1.validate(release, self.routing, self.groups, root)

    def test_dashboard_keeps_release_gates_separate(self):
        page = build_progress.render(self.groups)
        self.assertIn("Version one release gates", page)
        self.assertIn("Related checklist areas", page)
        for entry in self.release["requirements"]:
            self.assertIn(entry["id"] + " " + entry["name"], page)
        self.assertEqual(sum(v1.summary(self.release).values()),
                         sum(len(entry["gates"]) for entry in self.release["requirements"]))


if __name__ == "__main__":
    unittest.main()
