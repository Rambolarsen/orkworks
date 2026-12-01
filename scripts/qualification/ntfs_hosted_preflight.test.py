from copy import deepcopy
import io
from hashlib import sha256
import json
from pathlib import Path
import unittest
from unittest.mock import Mock, patch

import ntfs_hosted_preflight as host
import ntfs_hosted_wire as wire
from ntfs_registry_durability import NEW_DIGEST


NONCE = "fixture-nonce"
VOLUME = "1234567890abcdef"
SERIAL = "OW0123456789abcdef"


def identity(n):
    return {"volume": VOLUME, "fileId": f"{n:032x}"}


class Serial(io.BytesIO):
    def __init__(self, messages):
        super().__init__(b"".join((json.dumps(message) + "\n").encode("ascii") for message in messages))
        self.sent = []

    def write(self, data):
        self.sent.append(json.loads(data))
        return len(data)


def envelope(kind, **values):
    return {"kind": kind, "nonce": NONCE, **values}


class HostTests(unittest.TestCase):
    def setUp(self):
        self.boot = {"nonce": NONCE, "serial": SERIAL, "mode": "publish", "size": 1 << 30}
        self.ready = envelope("ready", serial=SERIAL, mode="publish", volume=VOLUME,
                              filesystem="NTFS", build=26300, python="3.14.10",
                              writeCache={"type": "write-back", "enabled": True, "flushSupported": True})
        self.scratch = {"anchor": "R:\\OrkWorksNtfs", "path": "R:\\OrkWorksNtfs\\orkworks-2376-fixture-" + "a" * 32,
                        "volume": VOLUME, "fileId": f"{6:032x}", "ancestorIds": [f"{7:032x}", f"{9:032x}"]}
        self.marker = {"case": "initial", "nonce": NONCE, "phase": "before-move",
                       "directories": [identity(1), identity(2)], "parent": identity(2),
                       "lock": identity(3), "prior": None,
                       "stage": {**identity(4), "sha256": NEW_DIGEST}}
        self.before = envelope("marker", lockError=33, marker=self.marker, scratch=self.scratch)
        self.after = {**self.before, "marker": {**self.marker, "phase": "after-move"}}

    def test_each_live_marker_is_acknowledged_and_retained_for_recovery(self):
        peer = Serial([self.ready, self.before, self.after, envelope("published")])
        result = host.exchange(peer, self.boot)
        self.assertEqual(result["marker"], self.after["marker"])
        self.assertEqual(result["scratch"], self.scratch)
        self.assertEqual(peer.sent, [envelope("arm"),
                                     envelope("ack", phase="before-move", sha256=wire.frame_digest(self.before)),
                                     envelope("ack", phase="after-move", sha256=wire.frame_digest(self.after))])

    def test_wrong_disk_never_arms(self):
        peer = Serial([{**self.ready, "serial": "another-disk"}])
        with self.assertRaises(ValueError):
            host.exchange(peer, self.boot)
        self.assertEqual(peer.sent, [])

    def test_disabled_flush_and_changed_recovery_cache_never_arm(self):
        invalid = {**self.ready, "writeCache": {"type": "write-back", "enabled": True,
                                               "flushSupported": False}}
        peer = Serial([invalid])
        with self.assertRaises(ValueError):
            host.exchange(peer, self.boot)
        self.assertEqual(peer.sent, [])

        other = {**self.ready, "mode": "recover", "writeCache": {
            "type": "write-through", "enabled": False, "flushSupported": True}}
        previous = {"disk": self.ready, "marker": self.after["marker"], "scratch": self.scratch}
        peer = Serial([other])
        with self.assertRaises(ValueError):
            host.exchange(peer, {**self.boot, "mode": "recover"}, previous)
        self.assertEqual(peer.sent, [])

    def test_runner_guard_requires_exact_initial_approved_dispatch(self):
        revision = "a" * 40
        env = {"GITHUB_ACTIONS": "true", "GITHUB_EVENT_NAME": "workflow_dispatch",
               "GITHUB_REPOSITORY": "Rambolarsen/orkworks", "GITHUB_ACTOR": "Rambolarsen",
               "GITHUB_TRIGGERING_ACTOR": "Rambolarsen", "GITHUB_RUN_ATTEMPT": "1",
               "GITHUB_REF": "refs/heads/main", "RUNNER_ARCH": "X64",
               "ORKWORKS_EXPECTED_REVISION": revision, "GITHUB_SHA": revision,
               "ORKWORKS_EXPECTED_IMAGE": "20261124.1", "ImageVersion": "20261124.1"}
        host.check_runner(env)
        for field, value in (("GITHUB_EVENT_NAME", "pull_request"), ("GITHUB_RUN_ATTEMPT", "2"),
                             ("GITHUB_TRIGGERING_ACTOR", "someone-else"),
                             ("GITHUB_SHA", "b" * 40), ("ImageVersion", "20261125.1")):
            with self.subTest(field=field), self.assertRaises(ValueError):
                host.check_runner({**env, field: value})

    def test_failing_guest_protocol_uses_only_orderly_powerdown(self):
        monitor = Serial([{"QMP": {}}])
        process = Mock()
        process.poll.return_value = None
        first = Mock()
        first.__enter__ = Mock(return_value=monitor)
        first.__exit__ = Mock(return_value=False)
        second = Mock()
        second.__enter__ = Mock(return_value=Serial([]))
        second.__exit__ = Mock(return_value=False)
        tpm = Mock()
        with (patch.object(host.subprocess, "Popen", return_value=process),
              patch.object(host, "start_tpm", return_value=tpm) as start_tpm,
              patch.object(host, "connect", side_effect=[first, second]),
              patch.object(host, "check_block", return_value={"boot": {"inode": 1}}),
              patch.object(host, "exchange", side_effect=ValueError("invalid marker")),
              patch.object(host, "qmp") as qmp,
              self.assertRaisesRegex(ValueError, "invalid marker")):
            host.run_boot(Path("offline"), Path("boot.raw"), Path("control.iso"), 10**12,
                          boot=self.boot)
        self.assertEqual([call.args[1] for call in qmp.call_args_list],
                         ["qmp_capabilities", "cont", "system_powerdown"])
        process.kill.assert_not_called()
        process.terminate.assert_not_called()
        tpm.kill.assert_not_called()
        start_tpm.assert_called_once()

    def test_bad_lock_and_changed_scratch_receive_no_ack(self):
        for invalid in (
            {**self.before, "lockError": 5},
            {**self.before, "scratch": {**self.scratch, "path": "C:\\outside"}},
        ):
            with self.subTest(invalid=invalid):
                peer = Serial([self.ready, invalid])
                with self.assertRaises(ValueError):
                    host.exchange(peer, self.boot)
                self.assertEqual(peer.sent, [envelope("arm")])
        peer = Serial([self.ready, self.before,
                       {**self.after, "scratch": {**self.scratch, "fileId": f"{8:032x}"}}])
        with self.assertRaises(ValueError):
            host.exchange(peer, self.boot)
        self.assertEqual([frame["kind"] for frame in peer.sent], ["arm", "ack"])

    def test_recovery_rejects_changed_content_or_wrong_disk(self):
        previous = {"disk": self.ready, "marker": self.after["marker"], "scratch": self.scratch}
        boot = {**self.boot, "mode": "recover"}
        ready = {**self.ready, "mode": "recover"}
        recovered = {field: self.marker[field] for field in ("parent", "directories", "lock")}
        recovered.update(registry=self.marker["stage"], pending=None)
        for changed in ("lock", "registry", "pending"):
            invalid = deepcopy(recovered)
            invalid[changed] = self.marker["lock"] if changed == "pending" else None
            with self.subTest(changed=changed), self.assertRaises(ValueError):
                host.exchange(Serial([ready, envelope("recovered", recovery=invalid)]), boot, previous)
        self.assertEqual(host.exchange(Serial([ready, envelope("recovered", recovery=recovered)]),
                                       boot, previous)["recovery"], recovered)

    def test_exfat_must_reach_explicit_refusal(self):
        boot = {**self.boot, "mode": "exfat"}
        ready = {**self.ready, "mode": "exfat", "filesystem": "exFAT", "volume": None}
        with self.assertRaises(ValueError):
            host.exchange(Serial([ready, envelope("published")]), boot)
        self.assertEqual(host.exchange(Serial([ready, envelope("refused")]), boot)["refusal"], "exFAT")

    def test_el_torito_redirect_changes_only_efi_entry_location(self):
        answer = b"verified no-prompt startup"
        expected = (536).to_bytes(4, "little")
        original = expected + b"-" * 12 + answer + b"trailer"
        with patch.multiple(host, EFI_BOOT_LBA_OFFSET=0, EFI_PROMPT_LBA=536,
                            EFI_NOPROMPT_LBA=1, ISO_SECTOR=16,
                            EFI_BOOT_BYTES=len(answer),
                            EFI_NOPROMPT_SHA256=sha256(answer).hexdigest()):
            media = io.BytesIO(original)
            host.redirect_installer_boot(media)
            self.assertEqual(media.getvalue(), (1).to_bytes(4, "little") + original[4:])
            rejected = io.BytesIO(expected + b"-" * 12 + b"x" * len(answer) + b"trailer")
            with self.assertRaises(ValueError):
                host.redirect_installer_boot(rejected)
            self.assertEqual(rejected.getvalue()[0:4], expected)

    def test_qmp_cold_shutdown_rejects_host_signals_and_guest_suspend(self):
        guest = {"event": "SHUTDOWN", "data": {"guest": True, "reason": "guest-shutdown"}}
        host_signal = {"event": "SHUTDOWN", "data": {"guest": False, "reason": "host-signal"}}
        suspend = {"event": "SUSPEND_DISK", "data": {}}
        with patch.object(host.secrets, "token_hex", return_value="id"):
            peer = Serial([guest, {"return": {}, "id": "id"}])
            events = []
            host.qmp(peer, "system_powerdown", events=events)
            host.expect_shutdown(peer, events, "guest-shutdown")
        for invalid in (host_signal, suspend):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                host.expect_shutdown(Serial([invalid]), [], "guest-shutdown")

    def test_installer_boots_once_with_only_blank_os_disk_and_readonly_media(self):
        root = Path("scratch")
        args = host.qemu_arguments(root, root / "boot.raw", root / "media.iso",
                                   installer=root / "windows.iso")
        self.assertIn("-no-reboot", args)
        self.assertNotIn("scratch-device", " ".join(args))
        nodes = [json.loads(args[index + 1]) for index, key in enumerate(args) if key == "-blockdev"]
        self.assertTrue(next(node for node in nodes if node["node-name"] == "installer")["read-only"])
        self.assertNotIn("-no-reboot", host.qemu_arguments(root, root / "boot.raw", root / "media.iso"))

    def test_qemu_arguments_attach_only_owned_media_and_enable_no_host_shares(self):
        root = Path("scratch")
        scratch = root / "ntfs.raw"
        args = host.qemu_arguments(root, root / "boot.raw", root / "media.iso",
                                   data=scratch, serial=SERIAL)
        self.assertIn("-S", args)
        self.assertIn("-nodefaults", args)
        self.assertIn("-nic", args)
        self.assertEqual(args[args.index("-nic") + 1], "none")
        self.assertFalse({"-virtfs", "-fsdev", "-netdev", "-snapshot", "-daemonize"} & set(args))
        block_nodes = [json.loads(args[index + 1]) for index, key in enumerate(args) if key == "-blockdev"]
        data = next(node for node in block_nodes if node.get("filename") == str(scratch))
        self.assertEqual(data["cache"], {"direct": True, "no-flush": False})


if __name__ == "__main__":
    unittest.main()
