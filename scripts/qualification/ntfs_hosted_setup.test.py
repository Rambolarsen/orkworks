"""Offline checks of the hosted guest's setup sources. No setup code is executed."""

import re
import unittest
from pathlib import Path
from xml.etree import ElementTree

HERE = Path(__file__).resolve().parent
NS = {"u": "urn:schemas-microsoft-com:unattend"}
TOKEN = "ORKWORKS_NTFS_FIXTURE_PASSWORD"


class WindowsGuestSetupTests(unittest.TestCase):
    def setUp(self):
        self.answer_file = HERE / "ntfs_hosted_setup.xml"
        self.assertTrue(self.answer_file.is_file(), "missing guest answer file")
        self.answer = ElementTree.parse(self.answer_file).getroot()

    def component(self, setup_pass, name):
        component = self.answer.find(
            f"u:settings[@pass='{setup_pass}']/u:component[@name='{name}']", NS
        )
        self.assertIsNotNone(component, f"{name} missing in {setup_pass}")
        self.assertEqual(component.attrib["processorArchitecture"], "amd64")
        return component

    def value(self, node, path):
        return node.findtext("/".join("u:" + part for part in path.split("/")), namespaces=NS)

    def test_only_named_evaluation_image_goes_on_the_disposable_gpt_disk(self):
        setup = self.component("windowsPE", "Microsoft-Windows-Setup")
        disks = setup.findall("u:DiskConfiguration/u:Disk", NS)
        self.assertEqual(len(disks), 1)
        disk = disks[0]
        self.assertEqual(self.value(disk, "DiskID"), "0")
        self.assertEqual(self.value(disk, "WillWipeDisk"), "false")
        parts = disk.findall("u:CreatePartitions/u:CreatePartition", NS)
        self.assertEqual(
            [(self.value(part, "Order"), self.value(part, "Type")) for part in parts],
            [("1", "EFI"), ("2", "MSR"), ("3", "Primary")],
        )
        self.assertGreaterEqual(int(self.value(parts[0], "Size")), 300)
        self.assertEqual(self.value(parts[1], "Size"), "16")
        formats = disk.findall("u:ModifyPartitions/u:ModifyPartition", NS)
        self.assertEqual(
            [(self.value(part, "PartitionID"), self.value(part, "Format")) for part in formats],
            [("1", "FAT32"), ("3", "NTFS")],
        )
        image = setup.find("u:ImageInstall/u:OSImage", NS)
        self.assertEqual(self.value(image, "InstallTo/DiskID"), "0")
        self.assertEqual(self.value(image, "InstallTo/PartitionID"), "3")
        self.assertIsNone(self.value(image, "InstallToAvailablePartition"))
        metadata = image.findall("u:InstallFrom/u:MetaData", NS)
        self.assertEqual(
            [(self.value(item, "Key"), self.value(item, "Value")) for item in metadata],
            [("/IMAGE/NAME", "Windows 11 Enterprise Evaluation")],
        )
        self.assertEqual(self.value(setup, "EnableNetwork"), "false")
        self.assertEqual(self.value(setup, "DynamicUpdate/Enable"), "false")
        self.assertEqual(self.value(setup, "UserData/AcceptEula"), "true")
        self.assertEqual(self.value(image, "WillShowUI"), "Never")

    def test_oobe_uses_the_ordinary_local_fixture_account(self):
        shell = self.component("oobeSystem", "Microsoft-Windows-Shell-Setup")
        self.assertEqual(self.value(shell, "OOBE/HideOnlineAccountScreens"), "true")
        self.assertEqual(self.value(shell, "OOBE/HideWirelessSetupInOOBE"), "true")
        accounts = shell.findall("u:UserAccounts/u:LocalAccounts/u:LocalAccount", NS)
        self.assertEqual(len(accounts), 1)
        self.assertEqual(self.value(accounts[0], "Name"), "OrkFixture")
        self.assertEqual(self.value(accounts[0], "Group"), "Users")
        self.assertEqual(self.value(accounts[0], "Password/Value"), TOKEN)
        self.assertEqual(self.value(accounts[0], "Password/PlainText"), "true")
        template = self.answer_file.read_text(encoding="utf-8")
        self.assertNotIn("SkipMachineOOBE", template)
        self.assertIsNone(shell.find("u:AutoLogon", NS))
        self.assertEqual(template.count(TOKEN), 1)
        ElementTree.fromstring(template.replace(TOKEN, "Aa1ExampleOnly" * 2))

    def test_specialize_hook_and_orderly_shutdown_are_separate(self):
        deploy = self.component("specialize", "Microsoft-Windows-Deployment")
        hook = self.value(deploy, "RunSynchronous/RunSynchronousCommand/Path")
        self.assertIn("OrkWorksNtfsInstall.txt", hook)
        self.assertIn("ntfs_hosted_setup.ps1", hook)
        self.assertLessEqual(len(hook), 259)
        self.assertNotIn("shutdown", hook.lower())
        self.assertEqual(self.value(deploy, "RunSynchronous/RunSynchronousCommand/WillReboot"), "Never")
        script = (HERE / "ntfs_hosted_setup.ps1").read_text(encoding="utf-8")
        self.assertIn("IMAGE_STATE_COMPLETE", script)
        self.assertIn("ORKWORKS_NTFS_INSTALLED", script)
        shutdown = re.findall(r"(?im)^.*shutdown\.exe.*$", script)
        self.assertEqual(len(shutdown), 1)
        self.assertRegex(shutdown[0], r"/s\s+/t\s+0\b")
        self.assertNotIn("/f", shutdown[0].lower())

    def test_boot_task_is_gated_and_fixture_task_uses_limited_local_logon(self):
        script = (HERE / "ntfs_hosted_setup.ps1").read_text(encoding="utf-8")
        self.assertRegex(script, r"-UserId \$user\.SID\.Value -LogonType S4U -RunLevel Limited\b")
        self.assertIn("Add-SourceAccess $acl $user.SID 'ReadAndExecute'", script)
        self.assertRegex(script, r"(?s)'OrkWorksNtfsBoot\.json'.+?\$media\.Count -eq 0.+?ntfs_hosted_guest\.ps1")
        self.assertIn("SUB_BUTTONS PBUTTONACTION 3", script)


if __name__ == "__main__":
    unittest.main()
