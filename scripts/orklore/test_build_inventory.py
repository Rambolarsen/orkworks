"""Invented archives only. The full historical bundle stays off CI."""

import hashlib
import json
import io
from contextlib import redirect_stdout
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import build_inventory as inventory


def digest(data):
    return hashlib.sha256(data).hexdigest()


class InventoryTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.archive = Path(directory.name) / "private-filename.zip"
        self.files = {name: name.encode() for name in inventory.PINS}
        self.files["SOURCE_REVISION"] = (inventory.REVISION + "\n").encode()
        pins = {name: digest(data) for name, data in self.files.items()}
        mock = patch.object(inventory, "PINS", pins)
        mock.start()
        self.addCleanup(mock.stop)

    def write(self):
        with zipfile.ZipFile(self.archive, "w") as archive:
            for name, data in self.files.items():
                archive.writestr(name, data)
        return digest(self.archive.read_bytes())

    def test_matching_bytes_still_block_both_targets(self):
        with patch.object(inventory, "BUNDLE_SHA256", self.write()):
            report = inventory.inspect_bundle(self.archive)
        self.assertEqual(report["integrity"], "match")
        self.assertEqual(set(report["targets"]), {"macos-arm64", "windows-x64"})
        for target in report["targets"].values():
            self.assertEqual(target["execution"], "blocked")
            self.assertIn("trusted controller signer", target["missing_before_prototype"])
            self.assertIn("observed guest boot and privileges", target["missing_native_results"])
            self.assertIsNone(target["verified_signer"])
        self.assertNotIn(str(self.archive), json.dumps(report))

    def test_self_reported_approval_is_rejected_before_zip_parsing(self):
        expected = self.write()
        self.files["arm64/inventory.json"] = b'{"status":"approved"}'
        self.files["SHA256SUMS"] = b"new checksums"
        self.write()
        with patch.object(inventory, "BUNDLE_SHA256", expected), patch.object(
            zipfile, "ZipFile", side_effect=AssertionError("parsed untrusted archive")
        ):
            report = inventory.inspect_bundle(self.archive)
        self.assertEqual(report["integrity"], "archive mismatch")
        self.assertNotIn("targets", report)

    def test_independent_component_pins_catch_inconsistent_release(self):
        for name in ("controllers/windows-x64.exe", "arm64/kernel", "amd64/initramfs.cpio",
                     "SOURCE_REVISION", "scripts/orklore/host_assertion.rs"):
            with self.subTest(name=name):
                original = self.files.pop(name)
                with patch.object(inventory, "BUNDLE_SHA256", self.write()):
                    self.assertEqual(inventory.inspect_bundle(self.archive)["integrity"],
                                     "component mismatch")
                self.files[name] = b"changed"
                with patch.object(inventory, "BUNDLE_SHA256", self.write()):
                    self.assertEqual(inventory.inspect_bundle(self.archive)["integrity"],
                                     "component mismatch")
                self.files[name] = original

    def test_missing_and_oversized_archives_do_not_disclose_paths(self):
        for create in (False, True):
            if create:
                self.archive.write_bytes(b"oversize")
            with patch.object(inventory, "MAX_BYTES", 4):
                result = inventory.inspect_bundle(self.archive)
            self.assertNotEqual(result["integrity"], "match")
            self.assertNotIn(self.archive.name, json.dumps(result))

    def test_cli_never_signals_permission_to_launch(self):
        for expected, code in ((self.write(), 3), ("0" * 64, 1)):
            output = io.StringIO()
            with patch.object(inventory, "BUNDLE_SHA256", expected), redirect_stdout(output):
                self.assertEqual(inventory.main([str(self.archive)]), code)
            self.assertNotIn(self.archive.name, output.getvalue())
            self.assertEqual(json.loads(output.getvalue())["integrity"] == "match", code == 3)

    def test_swapping_architectures_cannot_pass_the_component_check(self):
        arm, x64 = "arm64/kernel", "amd64/kernel"
        self.files[arm], self.files[x64] = self.files[x64], self.files[arm]
        with patch.object(inventory, "BUNDLE_SHA256", self.write()):
            self.assertEqual(inventory.inspect_bundle(self.archive)["integrity"],
                             "component mismatch")
