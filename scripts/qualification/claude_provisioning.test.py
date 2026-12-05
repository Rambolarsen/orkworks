"""Offline provisioning gate fixtures; never launch QEMU or a guest."""
from copy import deepcopy
from dataclasses import replace
import json
from pathlib import Path as FilePath, PurePosixPath as Path
import subprocess
import sys
import unittest

try:
    import claude_provisioning as provision
except ModuleNotFoundError:
    provision = None

CHALLENGE = "ab" * 16
SCRATCH = Path("/isolated/provision")
QEMU = Path("/usr/bin/qemu-system-x86_64")
DEVICES = ("ICH9-LPC ICH9-SMB VGA fw_cfg_io hpet i8042 ich9-ahci ide-hd isa-pcspk isa-serial "
           "kvm-ioapic kvm-pit kvmclock kvmvapic mc146818rtc mch port92 ps2-kbd ps2-mouse "
           "q35-pcihost vmmouse vmport ide-cd ide-cd").split() + ["cfi.pflash01", "i8257", "kvm-i8259"] * 2 + ["smbus-eeprom"] * 8
PAUSED = {"status": "prelaunch", "singlestep": False, "running": False}
RUNNING = {"status": "running", "singlestep": False, "running": True}
RESET = [{"event": "SHUTDOWN", "data": {"guest": True, "reason": "guest-reset"}}]
SHUTDOWN = [{"event": "SHUTDOWN", "data": {"guest": True, "reason": "guest-shutdown"}}]
BLANK_SHA256 = "7af278781c0a4c4d5dc10ce1fcba2f55e5f11a3db31560f73c62d16c245772aa"
KEY_POLICY = ("7"*64, "8"*64, "9"*64, "0"*64)


class Process:
    returncode = None
    def poll(self):
        return self.returncode


def inventory(phase, milestone="boot"):
    args = provision.provisioning_arguments(QEMU, SCRATCH, phase)
    blocks, nodes = [], []
    for device, name, filename, read_only, qdev in (
        ("pflash0", "#block1", "/usr/share/OVMF/OVMF_CODE_4M.secboot.fd", True, "/machine/system.flash0"),
        ("pflash1", "#block2", str(SCRATCH / "uefi.raw"), False, "/machine/system.flash1"),
        ("", "boot", str(SCRATCH / "boot.raw"), False, "boot-device"),
        ("", "installer", str(SCRATCH / "installer.iso"), True, "installer-device"),
        ("", "answer", str(SCRATCH / "answer.iso"), True, "answer-device"),
    ):
        row = {"node-name": name, "file": filename, "drv": "raw", "ro": read_only, "backing_file_depth": 0}
        blocks.append({"device": device, "qdev": qdev, "inserted": row})
        nodes.extend([deepcopy(row), {**row, "node-name": name + "-file", "drv": "file"}])
    return {"argv": args, "devices": DEVICES[:], "challenge": CHALLENGE, "phase": milestone,
            "networkClients": [], "secureFlash": [True, True], "blocks": blocks, "nodes": nodes,
            "chardev": [{"label": "compat_monitor0", "filename": "unix:/isolated/provision/qmp.sock,server=on", "frontend-open": True},
                        {"label": "serial0", "filename": "file", "frontend-open": True}]}


def frame(kind, **extra):
    drafts = json.loads(FilePath(__file__).with_name("claude_provisioning_witnesses.json.in").read_text())
    data = drafts[kind]
    if data["challenge"] != "__RUN_CHALLENGE__":
        raise AssertionError("draft must not contain a real challenge")
    data["challenge"] = CHALLENGE
    return (json.dumps({**data, **extra}) + "\n").encode("ascii")


class ProvisioningTests(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(provision, "offline provisioning gate not implemented")
        self.now = 0
        self.initial = provision.Inputs(provision.FileEvidence(1, 1, 36*1024**3, BLANK_SHA256),
                                         provision.FileEvidence(1, 2, 540672, provision.STOCK_VARS_SHA256),
                                         provision.FileEvidence(1, 3, 5044094976, "3"*64),
                                         provision.FileEvidence(1, 4, 8192, "4"*64))
        self.gate = provision.ProvisioningGate(CHALLENGE, SCRATCH, self.initial,
                                               task_sha256="5"*64, probe_sha256="6"*64, key_policy=KEY_POLICY,
                                               installer_sha256="3"*64, answer_sha256="4"*64,
                                               clock=lambda: self.now)

    def begin(self, process, *, supplied=None, obs=None, available=100*1024**3, generation=None):
        self.ordinal = 0
        witness = provision.MonitorEvidence(generation or self.gate.launch_count + 1, 0,
                                             obs or inventory(self.gate.phase), PAUSED)
        return self.gate.begin(process, supplied or self.gate.expected_inputs, witness,
                               available_bytes=available, allocated_owned_bytes=0)

    def milestone(self, process, kind, *, generation=None, **extra):
        self.ordinal += 1
        gen = generation or self.gate.launch_count
        marker = provision.SerialEvidence(gen, self.ordinal, frame(kind, **extra))
        witness = provision.MonitorEvidence(gen, self.ordinal, inventory(self.gate.phase, "teardown"), RUNNING)
        self.gate.observe(process, marker, witness)

    def settle(self, process, events, stopped, *, streams_settled=True, generation=None):
        terminal = provision.TerminalEvidence(generation or self.gate.launch_count, self.ordinal+1, events, streams_settled)
        return self.gate.settle(process, terminal, stopped)

    def finished(self, state, *, complete=False, **changes):
        before = self.gate.expected_inputs
        ended = replace(before, disk=replace(before.disk, sha256=("a" if before.disk.sha256 != "a"*64 else "b")*64),
                        variables=replace(before.variables, sha256="c"*64))
        witness = provision.StoppedEvidence(self.gate.launch_count, ended, state, True, True, True, KEY_POLICY,
                                             "5"*64 if complete else None, "6"*64 if complete else None)
        return replace(witness, **changes)

    def first_reset(self, process=None):
        process = process or Process()
        self.begin(process)
        self.milestone(process, "winpe-start")
        process.returncode = 0
        witness = self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE")
        self.settle(process, RESET, witness, streams_settled=True)
        return witness

    def test_exact_provisioning_vectors_and_backend_roles(self):
        initial = inventory("installer-first"); restart = inventory("disk-first")
        self.assertEqual(len(initial["devices"]), 38)
        self.assertEqual([a.replace("boot-device,bootindex=2", "boot-device,bootindex=1").replace("installer-device,bootindex=1", "installer-device,bootindex=2") for a in initial["argv"]], restart["argv"])
        provision.verify_provisioning_inventory(initial, initial["argv"], "installer-first")
        for change in (lambda o: o["blocks"][3].update(qdev="answer-device"),
                       lambda o: o["blocks"][3]["inserted"].update(ro=False),
                       lambda o: o["nodes"].pop(), lambda o: o["devices"].pop(),
                       lambda o: o["networkClients"].append("unexpected")):
            obs = deepcopy(initial); change(obs)
            with self.assertRaises(ValueError):
                provision.verify_provisioning_inventory(obs, initial["argv"], "installer-first")

    def test_handoff_then_direct_completion(self):
        first = self.first_reset()
        self.assertEqual(self.gate.phase, "disk-first")
        self.assertEqual(self.gate.expected_inputs, first.inputs)
        process = Process(); self.begin(process); self.milestone(process, "specialize-ready"); self.milestone(process, "provision-complete")
        process.returncode = 0
        final = self.finished("IMAGE_STATE_COMPLETE", complete=True)
        self.settle(process, SHUTDOWN, final, streams_settled=True)
        self.assertEqual(self.gate.phase, "complete")
        self.assertEqual(self.gate.base_inputs, final.inputs)

    def test_one_optional_restart_then_completion(self):
        self.first_reset(); p = Process(); self.begin(p); self.milestone(p, "specialize-ready"); p.returncode = 0
        self.settle(p, RESET, self.finished("IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE"), streams_settled=True)
        p2 = Process(); self.begin(p2); self.milestone(p2, "provision-complete"); p2.returncode = 0
        self.settle(p2, SHUTDOWN, self.finished("IMAGE_STATE_COMPLETE", complete=True), streams_settled=True)
        self.assertEqual(self.gate.phase, "complete")
        self.assertEqual(self.gate.launch_count, 3)

    def test_wrong_writable_handoff_unavailable(self):
        self.first_reset()
        with self.assertRaises(ValueError):
            self.begin(Process(), supplied=self.initial)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_missing_milestone_or_wrong_owner_cannot_admit_restart(self):
        p = Process(); self.begin(p); p.returncode = 0
        with self.assertRaises(ValueError):
            self.settle(p, RESET, self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE"), streams_settled=True)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_stale_challenge_and_duplicate_frame_refused(self):
        p = Process(); self.begin(p)
        with self.assertRaises(ValueError):
            self.milestone(p, "winpe-start", challenge="cd"*16)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_wrong_live_process_or_inventory_refused(self):
        p = Process(); self.begin(p)
        with self.assertRaises(ValueError):
            self.milestone(Process(), "winpe-start")
        self.assertEqual(self.gate.phase, "unavailable")

    def test_host_reset_not_guest_reset(self):
        p = Process(); self.begin(p); self.milestone(p, "winpe-start"); p.returncode = 0
        with self.assertRaises(ValueError):
            self.settle(p, [{"event":"SHUTDOWN","data":{"guest":False,"reason":"guest-reset"}}], self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE"), streams_settled=True)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_missing_key_policy_witness_unavailable(self):
        p = Process(); self.begin(p); self.milestone(p, "winpe-start"); p.returncode = 0
        with self.assertRaises(ValueError):
            self.settle(p, RESET, self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE", key_policy=("7"*64, "8"*64, "9"*64, "1"*64)), streams_settled=True)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_capacity_shortfall_and_deadline(self):
        self.assertEqual(provision.required_free_bytes("qualification", 0), 86973087744)
        with self.assertRaises(ValueError):
            self.begin(Process(), available=1)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_late_milestone_refused(self):
        p = Process(); self.begin(p); self.now = 1501
        with self.assertRaises(ValueError):
            self.milestone(p, "winpe-start")
        self.assertEqual(self.gate.phase, "unavailable")

    def test_initial_blank_disk_and_stock_key_policy_required(self):
        changed = replace(self.initial, disk=replace(self.initial.disk, sha256="1"*64))
        with self.assertRaises(ValueError):
            provision.ProvisioningGate(CHALLENGE, SCRATCH, changed, task_sha256="5"*64,
                                       probe_sha256="6"*64, key_policy=KEY_POLICY, installer_sha256="3"*64, answer_sha256="4"*64)

    def test_repeated_milestone_refused(self):
        p = Process(); self.begin(p); self.milestone(p, "winpe-start")
        with self.assertRaises(ValueError):
            self.milestone(p, "winpe-start")
        self.assertEqual(self.gate.phase, "unavailable")

    def test_ambiguous_terminal_events_refused(self):
        p = Process(); self.begin(p); self.milestone(p, "winpe-start"); p.returncode = 0
        with self.assertRaises(ValueError):
            self.settle(p, RESET + RESET, self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE"), streams_settled=True)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_unsettled_original_exit_refused(self):
        p = Process(); self.begin(p); self.milestone(p, "winpe-start"); p.returncode = 0
        with self.assertRaises(ValueError):
            self.settle(p, RESET, self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE"), streams_settled=False)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_partial_completion_cannot_seal_base(self):
        self.first_reset(); p = Process(); self.begin(p); self.milestone(p, "specialize-ready"); self.milestone(p, "provision-complete"); p.returncode = 0
        final = self.finished("IMAGE_STATE_COMPLETE", complete=True, task_sha256="a"*64)
        with self.assertRaises(ValueError):
            self.settle(p, SHUTDOWN, final, streams_settled=True)
        self.assertIsNone(self.gate.base_inputs)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_multiple_frames_in_single_serial_observation_refused(self):
        p = Process(); self.begin(p)
        with self.assertRaises(ValueError):
            self.gate.observe(p, provision.SerialEvidence(1, 1, frame("winpe-start") * 2),
                              provision.MonitorEvidence(1, 1, inventory(self.gate.phase, "teardown"), RUNNING))
        self.assertEqual(self.gate.phase, "unavailable")

    def test_separate_approved_media_pin_rejects_observed_mismatch(self):
        with self.assertRaises(ValueError):
            provision.ProvisioningGate(CHALLENGE, SCRATCH, self.initial, task_sha256="5"*64,
                                       probe_sha256="6"*64, key_policy=KEY_POLICY,
                                       installer_sha256="b"*64, answer_sha256="4"*64)

    def test_stale_generation_refused_across_identical_disk_first_profiles(self):
        self.first_reset(); p = Process(); self.begin(p); self.milestone(p, "specialize-ready"); p.returncode = 0
        self.settle(p, RESET, self.finished("IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE"))
        p2 = Process(); self.begin(p2)
        with self.assertRaises(ValueError):
            self.milestone(p2, "provision-complete", generation=2)
        self.assertEqual(self.gate.phase, "unavailable")

    def test_observation_and_serial_generation_must_match(self):
        self.first_reset(); p = Process(); self.begin(p)
        with self.assertRaises(ValueError):
            self.gate.observe(p, provision.SerialEvidence(2, 1, frame("specialize-ready")),
                              provision.MonitorEvidence(1, 1, inventory(self.gate.phase, "teardown"), RUNNING))
        self.assertEqual(self.gate.phase, "unavailable")

    def test_stopped_disk_evidence_cannot_belong_to_previous_launch(self):
        self.first_reset(); p = Process(); self.begin(p); self.milestone(p, "specialize-ready"); self.milestone(p, "provision-complete"); p.returncode = 0
        with self.assertRaises(ValueError):
            self.settle(p, SHUTDOWN, self.finished("IMAGE_STATE_COMPLETE", complete=True, generation=1))
        self.assertIsNone(self.gate.base_inputs)

    def test_harmless_owned_process_exit(self):
        with subprocess.Popen([sys.executable,"-c","import sys; sys.stdin.buffer.read(1)"], stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as p:
            try:
                self.begin(p); self.milestone(p, "winpe-start"); p.stdin.write(b"x"); p.stdin.close(); p.wait(timeout=5)
                self.settle(p, RESET, self.finished("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE"), streams_settled=True)
            finally:
                if p.poll() is None:
                    p.kill(); p.wait(timeout=5)
        self.assertEqual(self.gate.phase, "disk-first")


if __name__ == "__main__":
    unittest.main()
