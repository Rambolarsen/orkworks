"""Offline tests for the Windows guest, using only job-owned fixture paths."""

from functools import partial
import io
from pathlib import PureWindowsPath
import unittest
from unittest.mock import patch

import ntfs_registry_durability as fixture
from ntfs_hosted_guest import Serial, _recover, make_scratch, relay_marker
from ntfs_hosted_wire import frame_digest, read_frame, write_frame


class GuestTests(unittest.TestCase):
    def test_recovery_rejects_a_different_anchor_before_opening_it(self):
        with self.assertRaisesRegex(ValueError, "scratch"):
            make_scratch({
                "anchor": "C:\\Windows",
                "path": "C:\\Windows\\" + fixture.ROOT_PREFIX + "a" * 32,
                "volume": "1" * 16,
                "fileId": "2" * 32,
                "ancestorIds": ["3" * 32, "4" * 32],
            }, "1" * 16)

    def test_recovery_reconstructs_the_exact_host_receipt(self):
        anchor = PureWindowsPath("R:/OrkWorksNtfs")
        path = anchor / (fixture.ROOT_PREFIX + "a" * 32)
        rec = {"anchor": str(anchor), "path": str(path), "volume": "1" * 16,
               "fileId": "2" * 32, "ancestorIds": ["3" * 32, "4" * 32]}
        recovered = make_scratch(rec, "1" * 16, path_type=PureWindowsPath)
        self.assertEqual(recovered, fixture.ScratchBase(
            anchor, path, "1" * 16, "2" * 32, ("3" * 32, "4" * 32)))

    def test_recovery_requires_the_published_file_identity(self):
        volume = "a" * 16
        ancestor_ids = ["1" * 32, "2" * 32]
        anchor = PureWindowsPath("R:/OrkWorksNtfs")
        scratch = {
            "anchor": str(anchor),
            "path": str(anchor / (fixture.ROOT_PREFIX + "f" * 32)),
            "volume": volume, "fileId": "3" * 32, "ancestorIds": ancestor_ids,
        }
        directories = [{"volume": volume, "fileId": digit * 32} for digit in ("4", "5")]
        lock = {"volume": volume, "fileId": "6" * 32}
        stage = {"volume": volume, "fileId": "7" * 32, "sha256": fixture.NEW_DIGEST}
        marker = {"case": "initial", "phase": "after-move", "nonce": "publication",
                  "parent": directories[1], "directories": directories, "lock": lock,
                  "prior": None, "stage": stage}
        arm = {"kind": "arm", "nonce": "recovery", "scratch": scratch, "marker": marker}
        recovered = {"parent": directories[1], "directories": directories, "lock": lock,
                     "registry": stage, "pending": None}

        with patch("ntfs_hosted_guest.make_scratch", partial(make_scratch, path_type=PureWindowsPath)):
            with patch.object(fixture, "read_recovery", return_value=recovered):
                self.assertEqual(_recover(arm, volume, tuple(ancestor_ids)), recovered)
            wrong = {**recovered, "registry": {**stage, "fileId": "8" * 32}}
            with (patch.object(fixture, "read_recovery", return_value=wrong),
                  self.assertRaisesRegex(ValueError, "recovery")):
                _recover(arm, volume, tuple(ancestor_ids))

    def test_serial_preserves_following_line(self):
        blocks = iter([b'ab', b'c\nnext\n'])
        serial = Serial()
        serial._read_chunk = lambda: next(blocks)
        self.assertEqual(serial.readline(20), b"abc\n")
        self.assertEqual(serial.readline(20), b"next\n")

    def test_serial_rejects_overlong_unterminated_frame(self):
        serial = Serial()
        serial._read_chunk = lambda: b'abc'
        self.assertEqual(serial.readline(5), b"abcab")

    def test_ack_binds_phase_and_entire_frame_before_release(self):
        marker = {"phase": "before-move"}
        scratch = {"volume": "abc"}
        sent = {"kind": "marker", "nonce": "nonce", "lockError": 33,
                "scratch": scratch, "marker": marker}
        class Channel:
            def __init__(self, ack):
                self.rx = io.BytesIO()
                self.tx = io.BytesIO()
                write_frame(self.rx, ack)
                self.rx.seek(0)

            def readline(self, size):
                return self.rx.readline(size)

            def write(self, data):
                return self.tx.write(data)

            def flush(self):
                pass

        ack = {"kind": "ack", "nonce": "nonce", "phase": marker["phase"],
               "sha256": frame_digest(sent)}
        channel = Channel(ack)
        relay_marker(channel, "nonce", scratch, marker)
        channel.tx.seek(0)
        self.assertEqual(read_frame(channel.tx), sent)
        for key, wrong in [("phase", "after-move"), ("sha256", "0" * 64)]:
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "acknowledgement"):
                relay_marker(Channel({**ack, key: wrong}), "nonce", scratch, marker)


if __name__ == "__main__":
    unittest.main()
