import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, patch

from edit_fixture import git, verify_edit
from preview import PreviewError, prepare, reserve, show_patch


IMAGE = "sha256:" + "a" * 64
GUEST = "b" * 64


class PreviewTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = prepare(Path(temp.name))
        self.name = reserve(self.work)
        (self.work.parent / "guest.cid").write_text(GUEST + "\n")
        self.read_guest = Mock(return_value=json.dumps({
            "run": self.name,
            "replacement": "approved\n",
        }).encode("utf-8"))

    def test_success_publishes_only_the_verified_unstaged_patch_once(self):
        show_patch(self.work, IMAGE, self.read_guest)
        self.assertEqual(verify_edit(self.work), "message.txt")
        self.read_guest.assert_called_once_with(GUEST, self.name, IMAGE)
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        git(self.work, "checkout", "HEAD", "--", "message.txt")
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.read_guest.assert_called_once_with(GUEST, self.name, IMAGE)

    def test_rename_failure_allows_retry_without_changing_the_checkout(self):
        with patch("preview.os.replace", side_effect=OSError("fixture rename failure")):
            with self.assertRaises(PreviewError):
                show_patch(self.work, IMAGE, self.read_guest)
        self.assertEqual((self.work / "message.txt").read_bytes(), b"draft\n")
        show_patch(self.work, IMAGE, self.read_guest)
        self.assertEqual(verify_edit(self.work), "message.txt")

    def test_a_launch_cannot_replace_the_recorded_guest(self):
        with self.assertRaises(PreviewError):
            reserve(self.work)

    def test_invalid_exports_leave_the_host_untouched(self):
        for body in (
            b'{"run":',
            b"x" * 4096,
            b'{"run":"other","replacement":"approved\\n"}',
            self.read_guest.return_value.replace(b'"replacement"', b'"path": "other.txt", "replacement"'),
            self.read_guest.return_value.replace(b'"replacement"', b'"replacement": "other", "replacement"'),
            self.read_guest.return_value.replace(b"approved", b"unexpected"),
        ):
            with self.subTest(body=body[:90]):
                self.read_guest.return_value = body
                with self.assertRaises(PreviewError):
                    show_patch(self.work, IMAGE, self.read_guest)
                self.assertEqual((self.work / "message.txt").read_bytes(), b"draft\n")
                self.assertEqual(git(self.work, "status", "--porcelain"), b"")

    def test_checkout_edits_during_export_reject_the_patch(self):
        control = self.work / "control.txt"

        def edit_during_export(*_):
            control.write_bytes(b"owner edit\n")
            return self.read_guest.return_value

        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, edit_during_export)
        self.assertEqual((self.work / "message.txt").read_bytes(), b"draft\n")
        self.assertEqual(control.read_bytes(), b"owner edit\n")

    def test_symlink_staged_changes_mode_and_stale_head_fail_before_export(self):
        message = self.work / "message.txt"
        source = self.work.parent / "outside"
        source.write_bytes(b"draft\n")
        message.unlink()
        message.symlink_to(source)
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.assertEqual(source.read_bytes(), b"draft\n")
        message.unlink()
        message.write_bytes(b"draft\n")
        message.chmod(0o755)
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        message.chmod(0o644)
        message.write_bytes(b"approved\n")
        git(self.work, "add", "message.txt")
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        git(self.work, "checkout", "HEAD", "--", "message.txt")
        git(self.work, "-c", "user.name=Offline Pilot", "-c", "user.email=pilot@invalid",
            "commit", "--allow-empty", "-qm", "Another baseline")
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.read_guest.assert_not_called()

    def test_a_branch_at_the_same_commit_is_not_the_prepared_baseline(self):
        git(self.work, "checkout", "-qb", "other")
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.read_guest.assert_not_called()

    def test_rejection_keeps_the_git_index_bytes(self):
        index = self.work / ".git" / "index"
        before = index.read_bytes()
        control = self.work / "control.txt"
        stamp = control.stat().st_mtime - 60
        os.utime(control, (stamp, stamp))
        self.read_guest.return_value = b"invalid"
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.assertEqual(index.read_bytes(), before)

    def test_missing_or_invalid_container_id_rejects_before_export(self):
        cid = self.work.parent / "guest.cid"
        cid.unlink()
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        cid.write_text("invalid")
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.read_guest.assert_not_called()

    def test_closed_or_unsuccessful_guest_cannot_publish(self):
        self.read_guest.side_effect = subprocess.CalledProcessError(1, "fixture guest")
        with self.assertRaises(PreviewError):
            show_patch(self.work, IMAGE, self.read_guest)
        self.assertEqual((self.work / "message.txt").read_bytes(), b"draft\n")


if __name__ == "__main__":
    unittest.main()
