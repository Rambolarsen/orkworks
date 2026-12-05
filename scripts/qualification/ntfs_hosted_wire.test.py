"""Offline checks for the hosted NTFS preflight protocol."""

from hashlib import sha256
from io import BytesIO
import unittest

import ntfs_hosted_wire as wire
from ntfs_registry_durability import NEW_DIGEST


class FrameTests(unittest.TestCase):
    def test_writes_and_hashes_the_same_canonical_frame(self):
        class FlushedStream(BytesIO):
            flushed = False

            def flush(self):
                self.flushed = True
                super().flush()

        stream = FlushedStream()
        frame = {"text": "\u00e9", "nonce": "run", "kind": "ready"}
        encoded = b'{"kind":"ready","nonce":"run","text":"\\u00e9"}\n'
        wire.write_frame(stream, frame)
        self.assertEqual(stream.getvalue(), encoded)
        self.assertTrue(stream.flushed)
        self.assertEqual(wire.frame_digest(frame), sha256(encoded).hexdigest())
        self.assertEqual(wire.read_frame(BytesIO(encoded + b"{}\n")), frame)

    def test_accepts_16_kib_including_line_feed(self):
        encoded = b'{"data":"' + b"x" * (16384 - len(b'{"data":""}\n')) + b'"}\n'
        frame = wire.read_frame(BytesIO(encoded))
        stream = BytesIO()
        wire.write_frame(stream, frame)
        self.assertEqual(stream.getvalue(), encoded)

    def test_rejects_oversize_frames_without_writing(self):
        stream = BytesIO(b'{}\n')
        stream.seek(0, 2)
        frame = {"data": "x" * 16384}
        with self.assertRaises(ValueError):
            wire.write_frame(stream, frame)
        self.assertEqual(stream.getvalue(), b'{}\n')

        source = BytesIO(b"{" + b" " * 16384 + b"}\n")
        with self.assertRaises(ValueError):
            wire.read_frame(source)
        self.assertLessEqual(source.tell(), 16384)

    def test_rejects_partial_ambiguous_or_invalid_frames(self):
        for sample in (
            b"", b"{}", b'{"utf8":"\xc3\xa9"}\n', b'[]\n', b"null\n", b"{\n",
            b'{"kind":"armed","kind":"ready"}\n',
            b'{"marker":{"phase":"before-move","phase":"after-move"}}\n',
            b'{"number":NaN}\n', b'{"number":1e1000}\n',
            b'{"marker":' + b'[' * 5000 + b']' * 5000 + b'}\n',
        ):
            with self.subTest(length=len(sample), prefix=sample[:60]), self.assertRaises(ValueError):
                wire.read_frame(BytesIO(sample))

    def test_limits_container_nesting_on_both_sides(self):
        payload = []
        for _ in range(30):
            payload = [payload]
        frame = {"payload": payload}
        stream = BytesIO()
        wire.write_frame(stream, frame)
        self.assertEqual(wire.read_frame(BytesIO(stream.getvalue())), frame)

        deeper = {"payload": [payload]}
        with self.assertRaises(ValueError):
            wire.write_frame(BytesIO(), deeper)

    def test_reports_short_writes(self):
        class ShortStream(BytesIO):
            def write(self, data):
                return super().write(data[:-1])

        with self.assertRaises(OSError):
            wire.write_frame(ShortStream(), {})

    def test_matches_exact_kind_nonce_and_fields(self):
        frame = {"kind": "ready", "nonce": "run", "volume": "witnessed"}
        self.assertEqual(wire.expect(frame, "ready", "run", ("volume",)), frame)
        for received in (
            {"kind": "ready", "nonce": "run"},
            {**frame, "unexpected": True},
            {**frame, "kind": "arm"},
            {**frame, "nonce": "older-run"},
        ):
            with self.subTest(received=received), self.assertRaises(ValueError):
                wire.expect(received, "ready", "run", ("volume",))


class ReceiptTests(unittest.TestCase):
    volume = "0123456789abcdef"
    nonce = "run"

    def identity(self, suffix):
        return {"volume": self.volume, "fileId": f"{suffix:032x}"}

    def setUp(self):
        parent = self.identity(2)
        self.before = {
            "case": "initial", "phase": "before-move", "nonce": self.nonce,
            "parent": parent, "directories": [self.identity(1), parent],
            "lock": self.identity(3), "prior": None,
            "stage": {**self.identity(4), "sha256": NEW_DIGEST},
        }
        self.after = {**self.before, "phase": "after-move"}
        self.recovery = {
            "parent": parent, "directories": self.before["directories"],
            "lock": self.before["lock"], "registry": self.before["stage"], "pending": None,
        }

    def verify_marker(self, marker, *, previous=None, volume=None):
        return wire.verify_publish_marker(marker, volume=volume or self.volume,
                                          nonce=self.nonce, previous=previous)

    def test_validates_both_phases_with_unchanged_witnesses(self):
        first = self.verify_marker(self.before)
        self.assertEqual(first, self.before)
        self.assertEqual(self.verify_marker(self.after, previous=first), self.after)

    def test_rejects_marker_for_wrong_disk(self):
        with self.assertRaises(ValueError):
            self.verify_marker(self.before, volume="fedcba9876543210")

    def test_rejects_duplicate_reordered_or_changed_markers(self):
        for marker, previous in (
            (self.after, None),
            (self.before, self.before),
            ({**self.after, "lock": self.identity(5)}, self.before),
            ({**self.before, "case": "first-use"}, None),
            ({**self.before, "nonce": "old-run"}, None),
        ):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                self.verify_marker(marker, previous=previous)

    def test_requires_complete_orderly_recovery(self):
        wire.verify_recovery(self.recovery, self.after)
        for mismatch in (
            {"parent": self.identity(5)},
            {"directories": list(reversed(self.recovery["directories"]))},
            {"lock": self.identity(5)},
            {"registry": {**self.recovery["registry"], "fileId": self.identity(5)["fileId"]}},
            {"registry": {**self.recovery["registry"], "sha256": "f" * 64}},
            {"pending": self.before["stage"]},
            {"unexpected": False},
        ):
            with self.subTest(mismatch=mismatch), self.assertRaises(ValueError):
                wire.verify_recovery({**self.recovery, **mismatch}, self.after)


if __name__ == "__main__":
    unittest.main()
