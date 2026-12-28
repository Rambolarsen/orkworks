"""No image downloads, guest execution, or VM socket required."""

import hashlib
import operator
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

from guest import endpoint, prepare


class GuestTests(unittest.TestCase):
    def test_fixed_candidate_is_the_pinned_source(self):
        code = Path(endpoint.__file__).with_name("add.py").read_bytes()
        self.assertEqual(hashlib.sha256(code).hexdigest(),
                         "1c3eafab9aa411fd3674bb233f9447d5e0d8b808c79c2b22fe7d721729c30f46")

    def test_only_complete_operand_pair_has_a_response(self):
        request = bytes.fromhex("00000002 00000003")
        self.assertEqual(endpoint.respond(request, operator.add), b"i\x00\x00\x00\x05")
        for data in [request[:7], request + b"x", request * 2, b"", b"pass"]:
            self.assertIsNone(endpoint.respond(data, operator.add))
        self.assertIsNone(endpoint.respond(bytes.fromhex("7fffffff 00000001"), operator.add))

    def test_host_never_imports_candidate(self):
        self.assertNotIn("guest.add", sys.modules)

    def test_driver_applet_and_order(self):
        with patch.object(endpoint.os, "spawnv", create=True, return_value=0) as spawn:
            endpoint.load_drivers()
        self.assertEqual([call.args[2] for call in spawn.call_args_list],
                         [["insmod", f"/drivers/{i}.ko"] for i in range(3)])

    def test_fragmented_request_needs_eof(self):
        request = bytes.fromhex("00000002 00000003")
        stream = Mock()
        stream.recv.side_effect = [request[:3], request[3:], b""]
        endpoint.serve_once(stream, operator.add)
        stream.sendall.assert_called_once_with(b"i\x00\x00\x00\x05")
        stream = Mock()
        stream.recv.side_effect = [request, b"x"]
        endpoint.serve_once(stream, operator.add)
        stream.sendall.assert_not_called()

    def test_reject_mismatched_source_before_parsing(self):
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "wrong.img"
            source.write_bytes(b"unverified")
            with self.assertRaisesRegex(ValueError, "digest"):
                with prepare.verified(source, "0" * 64):
                    self.fail("unverified bytes were made available")

    def test_archive_executable_modes(self):
        for path, expected in [("init", 0o555), ("usr/bin/python3.12", 0o555),
                               ("lib/ld-linux-aarch64.so.1", 0o555),
                               ("lib64/ld-linux-x86-64.so.2", 0o555),
                               ("usr/lib/libc.so.6", 0o444), ("guest/add.py", 0o444)]:
            with self.subTest(path=path):
                data = prepare.archive({path: b"fixture"})
                # A newc header precedes the NUL-terminated filename by 110 bytes.
                header = data.index(path.encode("ascii") + b"\0") - 110
                self.assertEqual(data[header:header + 6], b"070701")
                self.assertEqual(int(data[header + 14:header + 22], 16) & 0o777, expected)

    def test_archive_paths_and_order(self):
        files = {"usr/test": b"a", "init": b"b"}
        self.assertEqual(prepare.archive(files), prepare.archive(dict(reversed(files.items()))))
        for path in ["../file", "/absolute", "a/../b", "a//b", "a\0b", "."]:
            with self.assertRaises(ValueError):
                prepare.archive({path: b"no"})
