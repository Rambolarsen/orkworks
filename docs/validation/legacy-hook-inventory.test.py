import importlib.util
import json
import os
from pathlib import Path
import stat
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock


spec = importlib.util.spec_from_file_location("inventory", Path(__file__).with_name("legacy-hook-inventory.py"))
inventory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(inventory)


class InventoryTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name).resolve()
        self.directory = self.home / ".orkworks" / "hook-scripts"
        self.trace = self.directory / "report-harness-event-diagnostic.json"

    def inspect(self):
        result = inventory.inspect_account(self.home)
        self.assertEqual(result["removal"], "blocked")
        encoded = json.dumps(result)
        for secret in [str(self.home), "private", "customer", "report-harness-event-"]:
            self.assertNotIn(secret, encoded)
        return result

    def test_missing_directory_and_unrelated_files(self):
        self.assertEqual(self.inspect()["state"], "none-observed")
        self.directory.mkdir(parents=True)
        (self.directory / "report-harness-event.sh").write_text("private")
        (self.directory / "unrelated").mkdir()
        (self.directory / "unrelated" / self.trace.name).touch()
        self.assertEqual(self.inspect()["state"], "none-observed")

    def test_counts_logical_bytes_without_opening_content_or_changing_files(self):
        self.directory.mkdir(parents=True)
        self.trace.write_bytes(b"private")
        self.trace.with_suffix(".lock").touch()
        (self.directory / ".report-harness-event-customer").write_bytes(b"abc")
        (self.directory / (".report-harness-event-" + "1" * 32)).write_bytes(b"xy")
        os.utime(self.trace, (1000, 1000))
        before = {p.name: (p.read_bytes(), p.stat().st_mtime_ns) for p in self.directory.iterdir()}
        with mock.patch("builtins.open", side_effect=AssertionError("opened content")), \
                mock.patch("io.open", side_effect=AssertionError("opened content")):
            result = self.inspect()
        self.assertEqual(result["state"], "observed")
        self.assertEqual(result["groups"], {
            "trace": {"count": 1, "bytes": 7},
            "lock": {"count": 1, "bytes": 0},
            "possibleTemporary": {"count": 2, "bytes": 5},
        })
        self.assertEqual(before, {p.name: (p.read_bytes(), p.stat().st_mtime_ns)
                                  for p in self.directory.iterdir()})

    def test_lock_alone_is_visible(self):
        self.directory.mkdir(parents=True)
        self.trace.with_suffix(".lock").touch()
        result = self.inspect()
        self.assertEqual(result["state"], "observed")
        self.assertEqual(result["groups"]["trace"]["count"], 0)

    def test_unreadable_or_ambiguous_is_never_zero(self):
        self.directory.mkdir(parents=True)
        self.trace.mkdir()
        result = self.inspect()
        self.assertEqual(result["state"], "unavailable")
        self.assertNotIn("groups", result)
        with mock.patch.object(os, "scandir", side_effect=PermissionError("private")):
            self.assertEqual(self.inspect()["state"], "unavailable")

    def test_incomplete_scan_suppresses_partial_totals(self):
        self.directory.mkdir(parents=True)
        self.trace.touch()
        self.trace.with_suffix(".lock").touch()
        with mock.patch.object(inventory, "MAX_ENTRIES", 1):
            result = self.inspect()
        self.assertEqual(result["state"], "unavailable")
        self.assertNotIn("groups", result)

    def test_changed_scan_withholds_partial_counts(self):
        self.directory.mkdir(parents=True)
        with mock.patch.object(inventory, "scan", side_effect=[{}, {"private": ()}]):
            result = self.inspect()
        self.assertEqual(result["state"], "unavailable")
        self.assertEqual(result["reason"], "changed")
        self.assertNotIn("groups", result)

    @unittest.skipUnless(os.name == "posix", "POSIX ownership")
    def test_foreign_home_blocks_inspection(self):
        with mock.patch.object(os, "geteuid", return_value=-1):
            self.assertEqual(self.inspect()["reason"], "different-owner")

    def test_windows_reparse_flag(self):
        self.assertTrue(inventory.redirected(SimpleNamespace(st_mode=stat.S_IFDIR, st_file_attributes=0x400)))

    @unittest.skipIf(os.name == "nt", "POSIX link fixtures")
    def test_redirects_and_aliases_block_inspection(self):
        self.directory.mkdir(parents=True)
        other = self.home / "private"
        other.write_bytes(b"private")
        self.trace.symlink_to(other)
        self.assertEqual(self.inspect()["state"], "unavailable")
        self.trace.unlink()
        os.link(other, self.trace)
        self.assertEqual(self.inspect()["state"], "unavailable")
        self.directory.rename(self.home / "elsewhere")
        self.directory.symlink_to(self.home / "elsewhere")
        self.assertEqual(self.inspect()["state"], "unavailable")

    def test_no_path_or_delete_switch(self):
        with mock.patch.object(inventory, "inspect_account", side_effect=AssertionError("unexpected scan")):
            self.assertEqual(inventory.main(["--delete"]), 2)
            self.assertEqual(inventory.main(["private"]), 2)


if __name__ == "__main__":
    unittest.main()
