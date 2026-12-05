"""Offline adversarial checks for the Claude guest isolation evidence gate."""
from copy import deepcopy
from io import BytesIO
import json
from pathlib import PurePosixPath as Path
import socket
import unittest

from claude_guest_isolation import HostCanary, monitor_inventory, qemu_arguments, verify_isolation, verify_inventory


CHALLENGE = "ab" * 16
ENDPOINT = ["10.0.0.7", 12345]
# The candidate multiset is the full qualification inventory observed in #2718.
DEVICES = (
    "ICH9-LPC ICH9-SMB VGA fw_cfg_io hpet i8042 ich9-ahci ide-hd isa-pcspk isa-serial "
    "kvm-ioapic kvm-pit kvmclock kvmvapic mc146818rtc mch port92 ps2-kbd ps2-mouse "
    "q35-pcihost vmmouse vmport ide-cd"
).split() + ["cfi.pflash01", "i8257", "kvm-i8259"] * 2 + ["smbus-eeprom"] * 8
SCRATCH = Path("/isolated/boot-ab")
BOOT = SCRATCH / "boot.raw"
MEDIA = Path("/isolated/probe.iso")
QEMU = Path("/usr/bin/qemu-system-x86_64")
FIRMWARE = "/usr/share/OVMF/OVMF_CODE_4M.secboot.fd"


def backend_fixture():
    blocks, nodes = [], []
    for device, name, filename, read_only in (
        ("pflash0", "#block192", FIRMWARE, True),
        ("pflash1", "#block367", str(SCRATCH / "uefi.raw"), False),
        ("", "boot", str(BOOT), False),
        ("", "probe", str(MEDIA), True),
    ):
        inserted = {"node-name": name, "file": filename, "drv": "raw",
                    "ro": read_only, "backing_file_depth": 0}
        blocks.append({"device": device, "inserted": inserted})
        nodes.append(deepcopy(inserted))
        nodes.append({**inserted, "node-name": name + "-file", "drv": "file"})
    chars = [
        {"label": "compat_monitor0", "filename": "unix:/isolated/boot-ab/qmp.sock,server=on",
         "frontend-open": True},
        {"label": "serial0", "filename": "file", "frontend-open": True},
    ]
    return {"blocks": blocks, "nodes": nodes, "chardev": chars, "secureFlash": [True, True]}


def frame(**overrides):
    return BytesIO((json.dumps({
        "kind": "guest-isolation", "challenge": CHALLENGE, "build": 20348,
        "loopbackExchange": True, "activeAdapters": 0, "externalRoutes": 0,
        "canary": "unreachable", "canaryEndpoint": ENDPOINT, **overrides,
    }) + "\n").encode("ascii"))


class GuestIsolationTests(unittest.TestCase):
    def setUp(self):
        self.argv = qemu_arguments(QEMU, SCRATCH, BOOT, MEDIA)
        self.boot = {"argv": self.argv[:], "devices": sorted(DEVICES), "networkClients": [],
                     "challenge": CHALLENGE, "phase": "boot", **backend_fixture()}
        self.teardown = deepcopy(self.boot)
        self.teardown["phase"] = "teardown"
        self.canary = {"reachableBefore": True, "reachableAfter": True, "guestConnections": 0,
                       "challenge": CHALLENGE, "endpoint": ENDPOINT}

    def verify(self, guest=None):
        return verify_isolation(
            frame() if guest is None else guest, challenge=CHALLENGE, expected_build=20348,
            expected_argv=self.argv, allowed_devices=DEVICES, boot=self.boot,
            teardown=self.teardown, canary=self.canary, canary_endpoint=ENDPOINT,
        )

    def test_fixed_qemu_launch_is_offline_and_only_stages_read_only_input(self):
        self.assertEqual(self.argv[self.argv.index("-machine") + 1], "pc-q35-8.2,smm=on")
        self.assertEqual(self.argv[self.argv.index("-global") + 1],
                         "driver=cfi.pflash01,property=secure,value=on")
        self.assertEqual(len(DEVICES), 37)
        self.assertIn("ide-hd,bus=ide.0,drive=boot,id=boot-device,bootindex=1", self.argv)
        self.assertIn("ide-cd,bus=ide.1,drive=probe,id=probe-device", self.argv)
        self.assertEqual(self.argv[self.argv.index("-nic") + 1], "none")
        self.assertIn("-nodefaults", self.argv)
        self.assertNotIn("-netdev", self.argv)
        self.assertNotIn("-virtfs", self.argv)
        self.assertEqual(self.argv[self.argv.index("-serial") + 1],
                         "file:/isolated/boot-ab/com1.log")
        blocks = [json.loads(self.argv[i + 1]) for i, arg in enumerate(self.argv) if arg == "-blockdev"]
        self.assertEqual([row for row in blocks if row["node-name"] == "probe-file"], [{
            "driver": "file", "filename": "/isolated/probe.iso", "node-name": "probe-file", "read-only": True,
        }])
        self.assertEqual([row for row in blocks if row["node-name"] == "probe"], [{
            "driver": "raw", "file": "probe-file", "node-name": "probe", "read-only": True,
        }])

    def test_no_absolute_path_with_qemu_option_separator_or_shared_disk(self):
        for bad in (Path("relative.raw"), Path("/isolated/media,readonly=off.iso"),
                    Path("/isolated/foo/../boot.raw"), SCRATCH / "qmp.sock"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                qemu_arguments(QEMU, SCRATCH, bad, MEDIA)
        with self.assertRaises(ValueError):
            qemu_arguments(QEMU, SCRATCH, BOOT, BOOT)

    def test_receipt_requires_the_current_boot_and_both_independent_witnesses(self):
        self.assertEqual(self.verify(), {
            "kind": "guest-isolation-verified", "build": 20348, "challenge": CHALLENGE,
        })
        for changes in (
            {"challenge": "cd" * 16}, {"build": 26300}, {"loopbackExchange": False},
            {"activeAdapters": 1}, {"externalRoutes": True}, {"externalRoutes": 1},
            {"canary": "connected"}, {"canary": "observer-error"}, {"canaryEndpoint": ["10.0.0.8", 12345]},
        ):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.verify(frame(**changes))

    def test_tls_tunnel_and_non_pci_guest_channels_cannot_be_added(self):
        for extra in (["-netdev", "user,id=unexpected"], ["-device", "vhost-vsock-pci"],
                      ["-virtfs", "local,path=/host"]):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                verify_inventory({**self.boot, "argv": self.argv + extra}, self.argv, DEVICES)

    def test_inventory_drift_extra_device_or_network_backend_stops(self):
        for item, value in (
            ("devices", sorted(DEVICES + ["virtio-net-pci"])),
            ("devices", sorted(DEVICES + ["vhost-vsock-device"])),
            ("devices", sorted([d for d in DEVICES if d != "ide-cd"])),
            ("networkClients", ["user.0"]),
        ):
            with self.subTest(item=item, value=value), self.assertRaises(ValueError):
                verify_inventory({**self.boot, item: value}, self.argv, DEVICES)
        self.teardown["devices"].remove("isa-serial")
        with self.assertRaises(ValueError):
            self.verify()

    def test_monitor_preserves_device_counts_and_refuses_nonempty_network_info(self):
        def monitor(command, **arguments):
            if command == "human-monitor-command":
                if arguments["command-line"] == "info qtree":
                    return 'bus: pci.0\r\n  dev: ide-cd, id "probe"\r\n    dev: isa-serial, id ""\r\n'
                self.assertEqual(arguments["command-line"], "info network")
                return "netdev0: type=user\r\n"
            self.assertFalse(arguments)
            return backend_fixture()[{"query-block": "blocks", "query-named-block-nodes": "nodes",
                                      "query-chardev": "chardev"}[command]]

        snapshot = monitor_inventory(self.argv, monitor, challenge=CHALLENGE, phase="boot")
        self.assertEqual(snapshot["devices"], ["ide-cd", "isa-serial"])
        self.assertEqual(snapshot["networkClients"], ["netdev0: type=user"])
        with self.assertRaises(ValueError):
            verify_inventory(snapshot, self.argv, ["ide-cd", "isa-serial"])
        self.boot["devices"].append("ide-cd")
        with self.assertRaises(ValueError):
            self.verify()

    def test_monitor_collects_secure_flash_and_backend_observations(self):
        def monitor(command, **arguments):
            if command == "human-monitor-command":
                if arguments["command-line"] == "info qtree":
                    return "\n".join(
                        f'dev: {device}, id ""' + ("\n  secure = true" if device == "cfi.pflash01" else "")
                        for device in DEVICES
                    )
                self.assertEqual(arguments["command-line"], "info network")
                return ""
            self.assertFalse(arguments)
            return backend_fixture()[{"query-block": "blocks", "query-named-block-nodes": "nodes",
                                      "query-chardev": "chardev"}[command]]
        snapshot = monitor_inventory(self.argv, monitor, challenge=CHALLENGE, phase="boot")
        self.assertEqual(snapshot["secureFlash"], [True, True])
        verify_inventory(snapshot, self.argv, DEVICES)

    def test_backend_drift_cannot_pass_with_matching_argv_and_devices(self):
        for change in (
            lambda obs: obs["blocks"][3]["inserted"].update(ro=False),
            lambda obs: obs["blocks"][1]["inserted"].update(backing_file_depth=1),
            lambda obs: obs["nodes"].pop(),
            lambda obs: obs["nodes"][0].update(file="/foreign/wrong.fd"),
            lambda obs: obs["nodes"].append(deepcopy(obs["nodes"][0])),
            lambda obs: obs["nodes"][6].update(**{"node-name": "unexpected-probe"}),
            lambda obs: obs["chardev"].append({"label": "unexpected", "filename": "socket",
                                                "frontend-open": True}),
            lambda obs: obs["chardev"][0].update(filename="unix:/foreign/qmp.sock,server=on"),
            lambda obs: obs["secureFlash"].__setitem__(0, False),
        ):
            candidate = deepcopy(self.teardown)
            change(candidate)
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify_inventory(candidate, self.argv, DEVICES)

    def test_malformed_backend_identifiers_fail_closed(self):
        for change in (
            lambda obs: obs["blocks"][2].update(device=None),
            lambda obs: obs["blocks"][2].update(device=False),
            lambda obs: obs["blocks"][2].update(device="boot"),
            lambda obs: obs["nodes"][1].update(**{"node-name": ""}),
            lambda obs: obs["nodes"][1].update(**{"node-name": 42}),
            lambda obs: obs["nodes"][1].update(**{"node-name": None}),
        ):
            candidate = deepcopy(self.boot)
            change(candidate)
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify_inventory(candidate, self.argv, DEVICES)

    def test_invalid_caller_inputs_are_refused_as_value_errors(self):
        for allowed in (None, "q35-pcihost", b"q35-pcihost"):
            with self.subTest(allowed=allowed), self.assertRaises(ValueError):
                verify_inventory(self.boot, self.argv, allowed)
        with self.assertRaises(ValueError):
            qemu_arguments(QEMU, SCRATCH, BOOT, None)
        extra = self.argv + ["-netdev", "user,id=unexpected"]
        with self.assertRaises(ValueError):
            verify_inventory({**self.boot, "argv": extra}, extra, DEVICES)

    def test_canary_must_have_live_positive_controls_and_zero_guest_connections(self):
        original = self.canary
        for changes in ({"reachableBefore": False}, {"reachableAfter": False},
                        {"guestConnections": 1}, {"guestConnections": False},
                        {"challenge": "cd" * 16}, {"endpoint": ["10.0.0.7", 12346]}):
            self.canary = {**original, **changes}
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.verify()

    def test_earlier_boot_or_reused_boot_inventory_cannot_be_the_teardown_witness(self):
        self.teardown["challenge"] = "cd" * 16
        with self.assertRaises(ValueError):
            self.verify()
        self.teardown = self.boot
        with self.assertRaises(ValueError):
            self.verify()

    def test_live_harmless_canary_counts_connections_except_its_own_exact_controls(self):
        with HostCanary("127.0.0.1", challenge=CHALLENGE) as canary:
            self.assertEqual(canary.evidence(), {
                "reachableBefore": True, "reachableAfter": True, "guestConnections": 0,
                "challenge": CHALLENGE, "endpoint": list(canary.address),
            })
            with self.assertRaises(ValueError):
                canary.evidence()
        with HostCanary("127.0.0.1", challenge=CHALLENGE) as canary:
            with socket.create_connection(canary.address, timeout=1):
                pass
            self.assertEqual(canary.evidence(), {
                "reachableBefore": True, "reachableAfter": True, "guestConnections": 1,
                "challenge": CHALLENGE, "endpoint": list(canary.address),
            })
        with self.assertRaises(ValueError):
            HostCanary("0.0.0.0", challenge=CHALLENGE)

    def test_serial_parser_rejects_duplicate_oversized_extra_or_truncated_guest_data(self):
        bad = (
            frame().getvalue()[:-1],
            frame().getvalue().replace(b'"activeAdapters": 0', b'"activeAdapters": 1, "activeAdapters": 0'),
            frame(text="x" * 5000).getvalue(),
            frame(command="not a receipt field").getvalue(),
        )
        for data in bad:
            with self.subTest(length=len(data)), self.assertRaises(ValueError):
                self.verify(BytesIO(data))


if __name__ == "__main__":
    unittest.main()
