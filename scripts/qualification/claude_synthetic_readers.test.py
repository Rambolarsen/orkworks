"""Unit checks for synthetic observation helpers; no installed tools required."""
import json
import unittest
import tempfile
from pathlib import Path
from struct import unpack_from
from uuid import UUID

try:
    from claude_synthetic_readers import (firmware_fixture, partition_rows, synthetic_records,
                                          read_export, select_file, match_lookup, invocation_path, check_metadata, check_missing)
except ModuleNotFoundError:
    firmware_fixture = None


class SyntheticReaderTests(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(firmware_fixture)

    def test_artificial_firmware_volume_and_records(self):
        blob = firmware_fixture(synthetic_records())
        self.assertEqual(len(blob), 65536)
        self.assertEqual(blob[:16], bytes(16))
        self.assertEqual(UUID(bytes_le=blob[16:32]), UUID("fff12b8d-7696-4c8b-a985-2747075b4f50"))
        self.assertEqual(unpack_from("<Q", blob, 32)[0], len(blob))
        self.assertEqual(blob[40:44], b"_FVH")
        self.assertEqual(sum(unpack_from("<36H", blob)) & 0xffff, 0)
        self.assertEqual(UUID(bytes_le=blob[72:88]), UUID("aaf32c78-947b-439a-a180-2e144ec37792"))
        self.assertEqual(unpack_from("<I", blob, 88)[0], len(blob)-72)
        offset = 100
        for name, guid, attr, data in synthetic_records():
            start, state, reserved, actual_attr = unpack_from("<HBBI", blob, offset)
            self.assertEqual((start, state, reserved, actual_attr), (0x55aa, 0x3f, 0, attr))
            name_size, data_size = unpack_from("<II", blob, offset + 36)
            self.assertEqual(UUID(bytes_le=blob[offset+44:offset+60]), UUID(guid))
            self.assertEqual(blob[offset+60:offset+60+name_size], name.encode("utf-16-le") + b"\0\0")
            self.assertEqual(data_size, len(data))
            self.assertEqual(blob[offset+60+name_size:offset+60+name_size+data_size], data)
            offset = (offset+60+name_size+data_size+3) & ~3
        self.assertEqual(blob[offset:], b"\xff"*(len(blob)-offset))
        self.assertNotIn(b"MZ", blob[:16])

    def test_export_matches_exact_synthetic_bytes(self):
        records = synthetic_records()
        output = {"version": 2, "variables": [dict(name=r[0], guid=r[1], attr=r[2], data=r[3].hex()) for r in records]}
        self.assertEqual(read_export(json.dumps(output).encode()), records)
        output["variables"].append(output["variables"][0])
        with self.assertRaises(ValueError):
            read_export(json.dumps(output).encode())
        with self.assertRaises(ValueError):
            read_export(b'{"version":2,"version":2,"variables":[]}')
        with self.assertRaises(ValueError):
            read_export(b'{"version":2.0,"variables":[]}')

    def test_partition_rows_check_numeric_slots(self):
        text = "GUID Partition Table (EFI)\nUnits are in 512-byte sectors\n003: 000 0000002048 0000133119 0000131072 Synthetic EFI\n004: 001 0000133120 0000165887 0000032768 Synthetic MSR\n005: 002 0000165888 0000296959 0000131072 Synthetic NTFS\n"
        self.assertEqual(partition_rows(text), ((2048,133119),(133120,165887),(165888,296959)))
        with self.assertRaises(ValueError):
            partition_rows(text.replace("0000131072", "0000131071", 1))

    def test_multicall_invocation_preserves_measured_alias(self):
        with tempfile.TemporaryDirectory() as scratch:
            target = Path(scratch) / "multicall"
            target.write_bytes(b"fake tool")
            alias = Path(scratch) / "mmd"
            alias.symlink_to(target)
            self.assertEqual(invocation_path(alias), alias)
            self.assertEqual(invocation_path(alias).resolve(), target.resolve())

    def test_observed_metadata_uses_allocated_file_and_unnamed_data(self):
        fat = "Directory Entry: 21\nAllocated\nFile Attributes: File, Archive\nSize: 25\nName: PROOF.TXT\n"
        ntfs = "Entry: 64        Sequence: 1\nAllocated File\nLinks: 1\nName: State.ini\nAllocated Size: 32   \tActual Size: 0\nType: $DATA (128-2)   Name: N/A   Resident   size: 25\n"
        check_metadata(fat, "fat", "21", "PROOF.TXT", 25)
        check_metadata(ntfs, "ntfs", "64-128-2", "State.ini", 25)
        for text in (ntfs.replace("Allocated File", "Not Allocated File"),
                     ntfs.replace("Name: N/A   Resident", "Name: other   Resident"),
                     ntfs.replace("size: 25", "size: 0"), ntfs + ntfs.splitlines()[-1] + "\n"):
            with self.subTest(text=text), self.assertRaises(ValueError):
                check_metadata(text, "ntfs", "64-128-2", "State.ini", 25)

    def test_missing_name_is_observed_zero_exit_not_lookup_success(self):
        check_missing(0, b"File not found\n", b"")
        for status, out, err in ((1, b"", b"error"), (0, b"64\n", b""),
                                 (0, b"File not found\n", b"unexpected error")):
            with self.assertRaises(ValueError):
                check_missing(status, out, err)

    def test_lookup_address_grammar(self):
        self.assertEqual(match_lookup("64\n", "64-128-2"), "64")
        self.assertEqual(match_lookup("64-128-2\n", "64-128-2"), "64-128-2")
        for value in ("64-anything", "65", "64-128-3", "64\n64", "64-128"):
            with self.subTest(value=value), self.assertRaises(ValueError):
                match_lookup(value, "64-128-2")

    def test_select_allocated_regular_exact_name_only(self):
        text = "r/r 64-128-2:\tState.ini\nr/r 65-128-2:\tState.ini:OTHER\nr/r * 66-128-2:\tState.ini\n"
        self.assertEqual(select_file(text, "State.ini"), "64-128-2")
        with self.assertRaises(ValueError):
            select_file(text + "r/r 67-128-2:\tState.ini\n", "State.ini")
        with self.assertRaises(ValueError):
            select_file(text, "state.ini")


if __name__ == "__main__":
    unittest.main()
