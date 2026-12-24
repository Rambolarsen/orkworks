"""Offline checks for the public GitHub fallback."""
import unittest
from unittest.mock import patch

import finish_pr_public as api


class PublicCleanup(unittest.TestCase):
    def setUp(self):
        self.repo = {"full_name": api.REPO, "private": False}
        self.pr = {"number": 42, "state": "closed", "merged": True,
                   "base": {"repo": self.repo, "ref": "main"},
                   "head": {"repo": self.repo, "ref": "fix/a", "sha": "a" * 40}}

    def test_reference_and_origin(self):
        for ref in ("42", "https://github.com/Rambolarsen/orkworks/pull/42"):
            self.assertEqual(api.number("git@github.com:Rambolarsen/orkworks.git", ref), 42)
        with self.assertRaises(ValueError):
            api.number("https://github.com/other/orkworks.git", "42")
        with self.assertRaises(ValueError):
            api.number("https://github.com/Rambolarsen/orkworks", "https://github.com/other/repo/pull/42")

    def test_only_verified_merge(self):
        self.assertEqual(api.fields(self.pr, 42), [42, "MERGED", "main", "fix/a", "a"*40, api.REPO, "false"])
        for change in ({"number": 3}, {"merged": False}, {"merged": "false"}, {"state": "open"},
                       {"head": dict(self.pr["head"], repo=None)}, {"head": dict(self.pr["head"], sha="abc")},
                       {"base": dict(self.pr["base"], repo=dict(self.repo, private=True))},
                       {"head": dict(self.pr["head"], repo=dict(self.repo, full_name="other/fork"))}):
            with self.assertRaises(ValueError):
                api.fields(dict(self.pr, **change), 42)

    @patch.object(api, "get")
    def test_open_inventory(self, get):
        get.return_value = []
        api.check_open("fix/a")
        self.assertIn("head=Rambolarsen%3Afix%2Fa", get.call_args.args[0])
        for result in ([{"number": 12}], [{}]*100, {}, None):
            get.return_value = result
            with self.assertRaises(ValueError):
                api.check_open("fix/a")


if __name__ == "__main__":
    unittest.main()
