"""Offline adversarial checks for the Claude guest isolation evidence gate."""
from copy import deepcopy
from io import BytesIO
import json
from pathlib import Path
import socket
import unittest

from claude_guest_isolation import HostCanary, monitor_inventory, qemu_arguments, verify_isolation, verify_inventory


CHALLENGE = "ab" * 16
ENDPOINT = ["10.0.0.7", 12345]
DEVICES = {"Q35-pcihost", "ich9-ahci", "ide-hd", "ide-cd", "isa-serial"}
SCRATCH = Path("/isolated/boot-ab")
BOOT = SCRATCH / "boot.raw"
MEDIA = Path("/isolated/input.iso")
QEMU = Path("/usr/bin/qemu-system-x86_64")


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
                     "challenge": CHALLENGE, "phase": "boot"}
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
        self.assertEqual(self.argv[self.argv.index("-nic") + 1], "none")
        self.assertIn("-nodefaults", self.argv)
        self.assertNotIn("-netdev", self.argv)
        self.assertNotIn("-virtfs", self.argv)
        self.assertEqual(self.argv[self.argv.index("-serial") + 1],
                         "file:/isolated/boot-ab/com1.log")
        blocks = [json.loads(self.argv[i + 1]) for i, arg in enumerate(self.argv) if arg == "-blockdev"]
        self.assertEqual([row for row in blocks if row["node-name"] == "input-file"], [{
            "driver": "file", "filename": "/isolated/input.iso", "node-name": "input-file", "read-only": True,
        }])
        self.assertEqual([row for row in blocks if row["node-name"] == "input"], [{
            "driver": "raw", "file": "input-file", "node-name": "input", "read-only": True,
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
            ("devices", sorted(DEVICES | {"virtio-net-pci"})),
            ("devices", sorted(DEVICES | {"vhost-vsock-device"})),
            ("devices", sorted(DEVICES - {"ide-cd"})),
            ("networkClients", ["user.0"]),
        ):
            with self.subTest(item=item, value=value), self.assertRaises(ValueError):
                verify_inventory({**self.boot, item: value}, self.argv, DEVICES)
        self.teardown["devices"].remove("isa-serial")
        with self.assertRaises(ValueError):
            self.verify()

    def test_monitor_preserves_device_counts_and_refuses_nonempty_network_info(self):
        def monitor(command, **arguments):
            self.assertEqual(command, "human-monitor-command")
            if arguments["command-line"] == "info qtree":
                return 'bus: pci.0\r\n  dev: ide-cd, id "input"\r\n    dev: isa-serial, id ""\r\n'
            self.assertEqual(arguments["command-line"], "info network")
            return "netdev0: type=user\r\n"

        snapshot = monitor_inventory(self.argv, monitor, challenge=CHALLENGE, phase="boot")
        self.assertEqual(snapshot["devices"], ["ide-cd", "isa-serial"])
        self.assertEqual(snapshot["networkClients"], ["netdev0: type=user"])
        with self.assertRaises(ValueError):
            verify_inventory(snapshot, self.argv, ["ide-cd", "isa-serial"])
        self.boot["devices"].append("ide-cd")
        with self.assertRaises(ValueError):
            self.verify()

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
