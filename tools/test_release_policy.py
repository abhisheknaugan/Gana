import json
from pathlib import Path
import tempfile
import unittest

from package_game import package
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


if __name__ == "__main__":
    unittest.main()
