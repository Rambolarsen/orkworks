"""Harmless ISO/UDF fixtures; never read or boot the real evaluation media."""
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import os
import tempfile
import unittest
from unittest.mock import patch

from pycdlib import PyCdlib
try:
    import claude_installer_derivative as media
except ModuleNotFoundError:
    media = None


def fake_efi(fill):
    data = bytearray(fill * 1474560)
    data[11:36] = bytes.fromhex("000201010002e000400bf00900120002000000000000000000")
    data[510:512] = b"\x55\xaa"
    return bytes(data)


def make_iso(path, *, bad_geometry=False, duplicate=False):
    prompt, noprompt = fake_efi(b"P"), fake_efi(b"N")
    if bad_geometry:
        noprompt = noprompt[:510] + b"\0\0" + noprompt[512:]
    iso = PyCdlib()
    iso.new(interchange_level=3, udf="2.60")
    for iso_dir, udf_dir in (("/EFI", "/efi"), ("/EFI/MS", "/efi/microsoft"),
                             ("/EFI/MS/BOOT", "/efi/microsoft/boot")):
        iso.add_directory(iso_path=iso_dir, udf_path=udf_dir)
    members = [("/BIOS.IMG;1", "/bios.img", b"B" * 2048),
               ("/EFI/MS/BOOT/EFI.IMG;1", "/efi/microsoft/boot/efisys.bin", prompt),
               ("/EFI/MS/BOOT/NOPROMPT.IMG;1", "/efi/microsoft/boot/efisys_noprompt.bin", noprompt),
               ("/PAYLOAD.BIN;1", "/payload.bin", b"S" * 8192)]
    buffers = []
    for iso_path, udf_path, data in members:
        buf = BytesIO(data)
        buffers.append(buf)
        iso.add_fp(buf, len(data), iso_path=iso_path, udf_path=udf_path)
    iso.add_eltorito("/BIOS.IMG;1", platform_id=0)
    iso.add_eltorito("/EFI/MS/BOOT/EFI.IMG;1", platform_id=0xef, efi=True)
    if duplicate:
        iso.add_eltorito("/EFI/MS/BOOT/NOPROMPT.IMG;1", platform_id=0xef, efi=True)
    iso.write(str(path))
    iso.close()
    path.chmod(0o400)
    return media.MediaPin(path.stat().st_size, sha256(path.read_bytes()).hexdigest(),
                          sha256(prompt).hexdigest(), sha256(noprompt).hexdigest())


class InstallerDerivativeTests(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(media, "offline installer derivative helper not implemented")
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name).resolve()
        self.source = self.root / "source.iso"
        self.target = self.root / "derivative.iso"

    def derive(self, pin):
        return media._derive(self.source, self.target, pin, reserve_bytes=0)

    def test_catalog_only_derivative_preserves_named_payloads_and_original(self):
        pin = make_iso(self.source)
        original = self.source.read_bytes()
        receipt = self.derive(pin)
        actual = self.target.read_bytes()
        self.assertEqual(len(original), len(actual))
        self.assertEqual(self.source.read_bytes(), original)
        self.assertEqual(receipt["sourceSha256"], pin.sha256)
        self.assertEqual(receipt["derivativeSha256"], sha256(actual).hexdigest())
        offset = receipt["catalogFieldOffset"]
        self.assertNotEqual(original[offset:offset + 4], actual[offset:offset + 4])
        self.assertEqual(original[:offset] + original[offset+4:], actual[:offset] + actual[offset+4:])
        iso = PyCdlib()
        iso.open(str(self.target))
        entry = [e for s in iso.eltorito_boot_catalog.sections if s.platform_id == 0xef for e in s.section_entries][0]
        self.assertEqual(sha256(actual[entry.load_rba * 2048:entry.load_rba * 2048 + 1474560]).hexdigest(), pin.noprompt_sha256)
        iso.close()
        self.assertEqual(self.target.stat().st_mode & 0o777, 0o400)

    def test_production_pin_refuses_synthetic_source(self):
        make_iso(self.source)
        with self.assertRaises(ValueError):
            media.create_installer_derivative(self.source, self.target)
        self.assertFalse(self.target.exists())

    def test_wrong_digest_and_invalid_geometry_fail_without_output(self):
        pin = make_iso(self.source, bad_geometry=True)
        for case in (media.MediaPin(pin.size, "0" * 64, pin.prompt_sha256, pin.noprompt_sha256), pin):
            with self.subTest(case=case), self.assertRaises(ValueError):
                self.derive(case)
            self.assertFalse(self.target.exists())

    def test_competing_efi_entry_refused(self):
        pin = make_iso(self.source, duplicate=True)
        with self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())

    def test_destination_exists_or_alias_is_not_overwritten(self):
        pin = make_iso(self.source)
        self.target.write_bytes(b"unrelated")
        with self.assertRaises((ValueError, FileExistsError)):
            self.derive(pin)
        self.assertEqual(self.target.read_bytes(), b"unrelated")
        with self.assertRaises((ValueError, FileExistsError)):
            media._derive(self.source, self.source, pin, reserve_bytes=0)
        self.assertEqual(sha256(self.source.read_bytes()).hexdigest(), pin.sha256)

    def test_destination_symlink_refused(self):
        pin = make_iso(self.source)
        self.target.symlink_to(self.source)
        with self.assertRaises((ValueError, FileExistsError)):
            self.derive(pin)
        self.assertTrue(self.target.is_symlink())
        self.assertEqual(sha256(self.source.read_bytes()).hexdigest(), pin.sha256)

    def test_source_group_access_or_hardlink_refused(self):
        pin = make_iso(self.source)
        self.source.chmod(0o444)
        with self.assertRaises(ValueError):
            self.derive(pin)
        self.source.chmod(0o400)
        alias = self.root / "alias.iso"
        os.link(self.source, alias)
        with self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())

    def test_truncated_or_altered_copy_removed(self):
        pin = make_iso(self.source)
        def bad_copy(source, output):
            output.write(source.read(512))
        with patch.object(media, "_copy_source", bad_copy), self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())
        def altered_copy(source, output):
            data = bytearray(source.read())
            data[-1] ^= 1
            output.write(data)
        with patch.object(media, "_copy_source", altered_copy), self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())

    def test_replaced_destination_is_not_deleted_on_failure(self):
        pin = make_iso(self.source)
        unrelated = b"not the created artifact"
        def replace_destination(source, output):
            self.target.rename(self.root / "moved-owned.iso")
            self.target.write_bytes(unrelated)
            output.write(source.read(512))
        with patch.object(media, "_copy_source", replace_destination), self.assertRaises(ValueError):
            self.derive(pin)
        self.assertEqual(self.target.read_bytes(), unrelated)

    def test_source_path_replacement_refused_after_copy(self):
        pin = make_iso(self.source)
        copy = media._copy_source
        def replace_source(source, output):
            copy(source, output)
            self.source.rename(self.root / "retained-source.iso")
            self.source.write_bytes(b"new path identity")
        with patch.object(media, "_copy_source", replace_source), self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())
        self.assertEqual(self.source.read_bytes(), b"new path identity")

    def test_fragmented_efi_extent_refused(self):
        pin = make_iso(self.source)
        method = PyCdlib.get_file_byte_extents
        def fragmented(iso, **kwargs):
            result = method(iso, **kwargs)
            if kwargs.get("udf_path", "").endswith("efisys_noprompt.bin"):
                start, size = result[0]
                return [(start, size // 2), (start + size // 2, size // 2)]
            return result
        with patch.object(PyCdlib, "get_file_byte_extents", fragmented), self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())

    def test_failed_reopen_removes_only_created_derivative(self):
        pin = make_iso(self.source)
        original = media._inspect
        count = 0
        def fail_second(*args, **kwargs):
            nonlocal count
            count += 1
            if count == 2:
                raise ValueError("synthetic reopen failure")
            return original(*args, **kwargs)
        with patch.object(media, "_inspect", fail_second), self.assertRaises(ValueError):
            self.derive(pin)
        self.assertFalse(self.target.exists())
        self.assertEqual(sha256(self.source.read_bytes()).hexdigest(), pin.sha256)


if __name__ == "__main__":
    unittest.main()
