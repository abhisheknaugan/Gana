import json
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

from package_game import archive_sha256, package
from release_policy import check_policy, load_policy


class ReleasePolicyTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.exe = self.root / "game.exe"
        self.exe.write_bytes(b"game")
        self.assets = self.root / "assets"
        self.assets.mkdir()
        (self.assets / "texture.bin").write_bytes(b"texture")
        self.zip = self.root / "game.zip"
        package(self.exe, self.assets, self.zip, "windows")
        self.policy_path = self.root / "policy.json"

    def policy(self, **fields):
        self.policy_path.write_text(json.dumps({"format": 1, "platform": "windows", **fields}),
                                    encoding="utf-8")
        return load_policy(self.policy_path)

    def test_pass_and_exact_limits(self):
        policy = self.policy(max_total_bytes=11, max_file_bytes=7, max_file_count=2,
                             required_files=["assets/texture.bin"])
        result = check_policy(self.zip, policy)
        self.assertTrue(result["passed"])
        self.assertEqual(result["total_bytes"], 11)

    def test_reports_all_violations(self):
        policy = self.policy(platform="linux", require_player=True, max_total_bytes=10,
                             max_file_bytes=3, max_file_count=1,
                             required_files=["assets/missing"], forbidden_dirs=["assets"])
        result = check_policy(self.zip, policy)
        self.assertFalse(result["passed"])
        self.assertEqual(len(result["errors"]), 8)

    def test_invalid_policy(self):
        for fields in ({"max_file_count": True}, {"max_total_bytes": -1},
                       {"required_files": ["../escape"]}, {"forbidden_dirs": ["assets/"]},
                       {"require_player": 1}, {"unknown": 1},
                       {"required_files": ["assets/a", "assets/a"]}):
            with self.subTest(fields=fields), self.assertRaises(ValueError):
                self.policy(**fields)
        self.policy_path.write_text('{"format":1,"format":1,"platform":"windows"}', encoding="utf-8")
        with self.assertRaises(ValueError):
            load_policy(self.policy_path)

    def test_corrupt_package_is_never_accepted(self):
        self.zip.write_bytes(b"not a zip")
        with self.assertRaises(Exception):
            check_policy(self.zip, self.policy())

    def test_baseline_growth_and_platform(self):
        policy = self.policy(max_growth_bytes=2)
        self.assertFalse(check_policy(self.zip, policy)["passed"])
        self.exe.write_bytes(b"game-v2")
        next_zip = self.root / "next.zip"
        package(self.exe, self.assets, next_zip, "windows")
        result = check_policy(next_zip, policy, self.zip)
        self.assertEqual(result["growth_bytes"], 3)
        self.assertFalse(result["passed"])
        self.assertTrue(check_policy(next_zip, self.policy(max_growth_bytes=3), self.zip)["passed"])
        other = self.root / "linux.zip"
        package(self.exe, self.assets, other, "linux")
        self.assertFalse(check_policy(next_zip, policy, other)["passed"])

    def test_growth_explanation_accounts_for_added_and_removed_files(self):
        (self.assets / "texture.bin").unlink()
        (self.assets / "new.bin").write_bytes(b"new")
        next_zip = self.root / "next.zip"
        package(self.exe, self.assets, next_zip, "windows")
        result = check_policy(next_zip, self.policy(), self.zip, explain_growth=True)
        self.assertEqual(result["growth_bytes"], -4)
        self.assertEqual([c["delta_bytes"] for c in result["size_changes"]], [3, -7])
        self.assertEqual(sum(c["delta_bytes"] for c in result["size_changes"]), -4)

    def test_content_changes_detect_equal_size_edits(self):
        (self.assets / "texture.bin").write_bytes(b"changed")
        (self.assets / "new.bin").write_bytes(b"new")
        self.exe.write_bytes(b"game")
        candidate = self.root / "next.zip"
        package(self.exe, self.assets, candidate, "windows")
        result = check_policy(candidate, self.policy(), self.zip,
                              explain_growth=True, explain_changes=True)
        self.assertEqual(result["growth_bytes"], 3)
        self.assertEqual([c["kind"] for c in result["content_changes"]], ["added", "modified"])
        self.assertEqual([c["path"] for c in result["size_changes"]], ["assets/new.bin"])
        modified = result["content_changes"][1]
        self.assertNotEqual(modified["before_sha256"], modified["after_sha256"])
        (self.assets / "texture.bin").unlink()
        removed = self.root / "removed.zip"
        package(self.exe, self.assets, removed, "windows")
        changes = check_policy(removed, self.policy(), self.zip, explain_changes=True)["content_changes"]
        self.assertEqual([c["kind"] for c in changes], ["added", "removed"])

    def test_changed_file_budget_counts_content_not_size(self):
        (self.assets / "texture.bin").write_bytes(b"changed")
        candidate = self.root / "next.zip"
        package(self.exe, self.assets, candidate, "windows")
        policy = self.policy(max_changed_files=0)
        self.assertFalse(check_policy(candidate, policy)["passed"])
        result = check_policy(candidate, policy, self.zip)
        self.assertFalse(result["passed"])
        self.assertEqual(result["changed_file_count"], 1)
        self.assertTrue(check_policy(candidate, self.policy(max_changed_files=1), self.zip)["passed"])
        self.assertTrue(check_policy(self.zip, policy, self.zip)["passed"])
        for value in (-1, True, 1.5):
            with self.subTest(value=value), self.assertRaises(ValueError):
                self.policy(max_changed_files=value)

    def test_changed_payload_budget_counts_full_replacement_bytes(self):
        (self.assets / "texture.bin").write_bytes(b"changed")
        candidate = self.root / "next.zip"
        package(self.exe, self.assets, candidate, "windows")
        self.assertFalse(check_policy(candidate, self.policy(max_changed_payload_bytes=6), self.zip)["passed"])
        result = check_policy(candidate, self.policy(max_changed_payload_bytes=7), self.zip)
        self.assertTrue(result["passed"])
        self.assertEqual(result["growth_bytes"], 0)
        self.assertEqual(result["changed_payload_bytes"], 7)
        self.assertFalse(check_policy(candidate, self.policy(max_changed_payload_bytes=7))["passed"])
        (self.assets / "texture.bin").unlink()
        candidate = self.root / "removed.zip"
        package(self.exe, self.assets, candidate, "windows")
        result = check_policy(candidate, self.policy(max_changed_payload_bytes=0), self.zip)
        self.assertTrue(result["passed"])
        self.assertEqual(result["changed_payload_bytes"], 0)

    def test_cli_exit_codes(self):
        self.policy()
        script = str(Path(__file__).with_name("check_release_package.py"))
        command = [sys.executable, script, str(self.zip), str(self.policy_path)]
        success = subprocess.run(command, capture_output=True, text=True)
        self.assertEqual(success.returncode, 0)
        self.assertTrue(json.loads(success.stdout)["passed"])
        self.assertEqual(subprocess.run(command + ["--explain-changes"], capture_output=True).returncode, 2)
        compared = subprocess.run(command + ["--baseline", str(self.zip), "--explain-changes"],
                                  capture_output=True, text=True)
        self.assertEqual(compared.returncode, 0)
        self.assertEqual(json.loads(compared.stdout)["content_changes"], [])
        self.policy(max_total_bytes=0)
        self.assertEqual(subprocess.run(command, capture_output=True).returncode, 1)
        self.zip.write_bytes(b"invalid")
        self.assertEqual(subprocess.run(command, capture_output=True).returncode, 2)

    def test_pinned_assets(self):
        digest = hashlib.sha256(b"texture").hexdigest()
        policy = self.policy(required_sha256={"assets/texture.bin": digest})
        self.assertTrue(check_policy(self.zip, policy)["passed"])
        policy = self.policy(required_sha256={"assets/texture.bin": "0" * 64,
                                              "assets/missing": digest})
        self.assertEqual(len(check_policy(self.zip, policy)["errors"]), 2)
        for value in ({"assets/a": "bad"}, {"../a": digest}, {"assets/a": 123}):
            with self.subTest(value=value), self.assertRaises(ValueError):
                self.policy(required_sha256=value)

    def test_forbidden_directories_use_portable_matching(self):
        (self.assets / "Source").mkdir()
        (self.assets / "Source" / "mesh.obj").write_bytes(b"mesh")
        candidate = self.root / "source.zip"
        package(self.exe, self.assets, candidate, "windows")
        result = check_policy(candidate, self.policy(forbidden_dirs=["assets/source"]))
        self.assertIn("Forbidden file: assets/Source/mesh.obj", result["errors"])
        with self.assertRaises(ValueError):
            self.policy(forbidden_dirs=["assets/source", "assets/Source"])

    def test_release_evidence_is_bound_to_archive(self):
        policy = self.policy(required_checks=["clean_launch", "save_reload"])
        path = self.root / "evidence.json"
        report = {"format": 1, "platform": "windows", "machine": "test-pc",
                  "archive_sha256": archive_sha256(self.zip),
                  "checks": {"clean_launch": "pass", "save_reload": "pass"}}
        self.assertFalse(check_policy(self.zip, policy)["passed"])
        path.write_text(json.dumps(report), encoding="utf-8")
        self.assertTrue(check_policy(self.zip, policy, evidence=path)["passed"])
        report["checks"]["save_reload"] = "not_run"
        report["archive_sha256"] = "0" * 64
        report["platform"] = "linux"
        path.write_text(json.dumps(report), encoding="utf-8")
        self.assertEqual(len(check_policy(self.zip, policy, evidence=path)["errors"]), 3)

    def test_evidence_and_check_ids_are_strict(self):
        for checks in (["clean_launch", "clean_launch"], ["Bad ID"], [1], "clean_launch"):
            with self.subTest(checks=checks), self.assertRaises(ValueError):
                self.policy(required_checks=checks)
        from release_evidence import load_evidence
        path = self.root / "evidence.json"
        path.write_text('{"format":1,"format":1}', encoding="utf-8")
        with self.assertRaises(ValueError):
            load_evidence(path)
        path.write_text(json.dumps({"format": 1, "platform": "windows", "machine": "",
                                    "archive_sha256": "0" * 64, "checks": {"launch": "pass"}}),
                        encoding="utf-8")
        with self.assertRaises(ValueError):
            load_evidence(path)

    def test_evidence_template_never_marks_checks_passed_or_overwrites(self):
        from release_evidence import load_evidence
        self.policy(required_checks=["clean_launch", "save_reload"])
        output = self.root / "report.json"
        script = Path(__file__).with_name("create_release_evidence.py")
        command = [sys.executable, str(script), str(self.zip), str(self.policy_path),
                   str(output), "--machine", "clean-pc"]
        self.assertEqual(subprocess.run(command, capture_output=True).returncode, 0)
        report = load_evidence(output)
        self.assertEqual(set(report["checks"].values()), {"not_run"})
        self.assertFalse(check_policy(self.zip, self.policy(required_checks=["clean_launch"]),
                                      evidence=output)["passed"])
        original = output.read_bytes()
        self.assertEqual(subprocess.run(command, capture_output=True).returncode, 2)
        self.assertEqual(output.read_bytes(), original)


if __name__ == "__main__":
    unittest.main()
