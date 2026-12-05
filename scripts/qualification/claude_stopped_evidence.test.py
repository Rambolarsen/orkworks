"""Synthetic extraction records only; no raw disk, firmware, guest or tool execution."""
from dataclasses import replace
from hashlib import sha256
import unittest
from pathlib import Path
import xml.etree.ElementTree as ET

from claude_provisioning import FileEvidence, Inputs
try:
    from claude_stopped_evidence import inspect_extracted, Partition, File, Variable
except ModuleNotFoundError:
    inspect_extracted = None


class StoppedEvidenceTests(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(inspect_extracted)
        self.inputs = Inputs(FileEvidence(1, 1, 36 * 1024**3, "a" * 64),
                             FileEvidence(1, 2, 540672, "b" * 64),
                             FileEvidence(1, 3, 5044094976, "c" * 64),
                             FileEvidence(1, 4, 8192, "d" * 64))
        self.parts = (Partition("c12a7328-f81f-11d2-ba4b-00a0c93ec93b", 2048, 616447),
                      Partition("e3c9e316-0b5c-4db8-817d-f92df00215ae", 616448, 649215),
                      Partition("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7", 649216, 75495423))
        self.state = b"[State]\r\nImageState=IMAGE_STATE_COMPLETE\r\n"
        self.files = (File(2048, "EFI/Microsoft/Boot/bootmgfw.efi", b"fake EFI"),
                      File(2048, "EFI/Microsoft/Boot/BCD", b"fake BCD"),
                      File(649216, "Windows/System32/ntoskrnl.exe", b"fake kernel"),
                      File(649216, "Windows/Setup/State/State.ini", self.state),
                      File(649216, "Windows/System32/Tasks/OrkWorksQualification", b"fake task"),
                      File(649216, "ProgramData/OrkWorksQualification/claude-guest-isolation.ps1", b"fake probe"))
        self.variables = tuple(Variable(guid, name, 0x27, name.encode()) for guid, name in (
            ("8be4df61-93ca-11d2-aa0d-00e098032b8c", "PK"),
            ("8be4df61-93ca-11d2-aa0d-00e098032b8c", "KEK"),
            ("d719b2cb-3d3a-4596-a3bc-dad00e67656f", "db"),
            ("d719b2cb-3d3a-4596-a3bc-dad00e67656f", "dbx")))

    def inspect(self, **changes):
        args = dict(generation=2, inputs=self.inputs, partitions=self.parts,
                    files=self.files, variables=self.variables)
        return inspect_extracted(**(args | changes))

    def test_draft_answer_is_non_executable_and_one_disk_only(self):
        path = Path(__file__).with_name("claude_provisioning_answer.xml.in")
        ns = {"u": "urn:schemas-microsoft-com:unattend"}
        tree = ET.parse(path)
        self.assertEqual([x.get("pass") for x in tree.findall("u:settings", ns)],
                         ["windowsPE", "specialize", "oobeSystem"])
        self.assertEqual([x.text for x in tree.findall(".//u:DiskID", ns)], ["0", "0"])
        self.assertEqual(tree.findtext(".//u:WillWipeDisk", namespaces=ns), "false")
        self.assertEqual([x.text for x in tree.findall(".//u:CreatePartition/u:Type", ns)],
                         ["EFI", "MSR", "Primary"])
        self.assertEqual(tree.findtext(".//u:MetaData/u:Key", namespaces=ns), "/IMAGE/INDEX")
        self.assertEqual(tree.findtext(".//u:MetaData/u:Value", namespaces=ns), "1")
        self.assertEqual(tree.findtext(".//u:EnableNetwork", namespaces=ns), "false")
        self.assertEqual(tree.findtext(".//u:DynamicUpdate/u:Enable", namespaces=ns), "false")
        self.assertEqual(tree.findtext(".//u:AcceptEula", namespaces=ns), "__OWNER_LICENSE_DECISION__")
        self.assertEqual([x.text for x in tree.findall(".//u:RunSynchronousCommand/u:Path", ns)],
                         ["__REVIEWED_WINPE_WITNESS_COMMAND__", "__REVIEWED_SPECIALIZE_WITNESS_COMMAND__"])
        self.assertEqual(tree.findtext(".//u:AdministratorPassword/u:Value", namespaces=ns),
                         "__PRIVATE_DISPOSABLE_PASSWORD__")
        self.assertFalse(tree.findall(".//u:AutoLogon", ns))

    def test_complete_receipt_hashes_exact_bytes(self):
        receipt = self.inspect()
        self.assertEqual(receipt.generation, 2)
        self.assertEqual(receipt.inputs, self.inputs)
        self.assertEqual(receipt.image_state, "IMAGE_STATE_COMPLETE")
        self.assertTrue(receipt.gpt and receipt.boot_files and receipt.installed_image)
        self.assertEqual(receipt.key_policy, tuple(sha256(v.data).hexdigest() for v in self.variables))
        self.assertEqual(receipt.task_sha256, sha256(b"fake task").hexdigest())
        self.assertEqual(receipt.probe_sha256, sha256(b"fake probe").hexdigest())

    def test_incomplete_state_requires_only_boot_and_image_paths(self):
        state = self.state.replace(b"COMPLETE", b"GENERALIZE_RESEAL_TO_OOBE")
        files = self.files[:3] + (replace(self.files[3], data=state),)
        receipt = self.inspect(files=files)
        self.assertEqual(receipt.image_state, "IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE")
        self.assertIsNone(receipt.task_sha256)
        self.assertIsNone(receipt.probe_sha256)
        specialized = ("\ufeff[State]\r\nImageState=IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE\r\n").encode("utf-16-le")
        files = self.files[:3] + (replace(self.files[3], data=specialized),)
        self.assertEqual(self.inspect(files=files).image_state, "IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE")
        with self.assertRaises(ValueError):
            self.inspect(files=files + self.files[4:])

    def test_reject_invalid_generation(self):
        for generation in (0, 4, True, "2"):
            with self.subTest(generation=generation), self.assertRaises(ValueError):
                self.inspect(generation=generation)

    def test_reject_wrong_partition_roles_bounds_and_overlap(self):
        for parts in (self.parts[:2], self.parts + (self.parts[2],),
                      (self.parts[1], self.parts[0], self.parts[2]),
                      (self.parts[0], replace(self.parts[1], first_lba=616447), self.parts[2]),
                      self.parts[:2] + (replace(self.parts[2], last_lba=36*1024**3//512),),
                      (replace(self.parts[0], last_lba=2048),) + self.parts[1:],
                      (self.parts[0], replace(self.parts[1], last_lba=616448), self.parts[2]),
                      self.parts[:2] + (replace(self.parts[2], last_lba=649216),)):
            with self.subTest(parts=parts), self.assertRaises(ValueError):
                self.inspect(partitions=parts)

    def test_reject_partial_duplicate_wrong_partition_and_unexpected_paths(self):
        for files in (self.files[:-1], self.files[:-1] + (self.files[0],),
                      (replace(self.files[0], partition_lba=649216),) + self.files[1:],
                      self.files[:-1] + (File(649216, "Windows/secret", b"fake"),),
                      (replace(self.files[0], data=b""),) + self.files[1:]):
            with self.subTest(files=files), self.assertRaises(ValueError):
                self.inspect(files=files)

    def test_reject_ambiguous_or_unrecognized_state(self):
        for state in (self.state + b"ImageState=IMAGE_STATE_COMPLETE\r\n",
                      b"[State]\nImageState=UNKNOWN\n", b"[State]\vImageState=IMAGE_STATE_COMPLETE\n", b"[Other]\nImageState=IMAGE_STATE_COMPLETE\n",
                      b"[State]\nImageState=IMAGE_STATE_COMPLETE\nExtra=1\n", b"x"*4097):
            with self.subTest(state=state[:100]), self.assertRaises(ValueError):
                self.inspect(files=self.files[:3] + (replace(self.files[3], data=state),) + self.files[4:])

    def test_reject_key_policy_ambiguity_and_wrong_namespace_attributes(self):
        for variables in (self.variables[:-1], self.variables[:-1] + (self.variables[0],),
                          (replace(self.variables[0], guid=self.variables[2].guid),) + self.variables[1:],
                          (replace(self.variables[0], attributes=7),) + self.variables[1:],
                          (replace(self.variables[0], data=b""),) + self.variables[1:],
                          tuple(replace(v, data=b"x"*200000) for v in self.variables)):
            with self.subTest(variables=[(v.name, v.guid, len(v.data)) for v in variables]), self.assertRaises(ValueError):
                self.inspect(variables=variables)


if __name__ == "__main__":
    unittest.main()
