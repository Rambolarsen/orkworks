"""Synthetic whole-host restores. Only the independent policy and witness survive."""
import unittest
from copy import deepcopy
from dataclasses import replace
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

from erasure_persistence import Authority, Experiment, Hold, Interrupted, decode, encode
from erasure_witness import Policy, Protected, Witness, Record, commitment
from secrets import token_hex


class Recovery(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.host = Authority()
        self.device = Witness()
        self.host.profile = token_hex(16)
        self.policy = Policy(self.device, self.host.profile, self.root)
        Experiment(self.root, self.host).enroll()
        self.device.record = Record(self.policy.profile, commitment(self.host.head))
        self.app = self.open()
        self.other = self.app.backup("b")

    def open(self):
        return Protected(self.root, self.host, self.policy, self.device, "writer")

    def restart(self):
        self.device.disconnect()
        self.app = self.open()
        self.app.recover()

    def files(self):
        return {p.name: p.read_bytes() for p in self.root.iterdir()}

    def snapshot(self):
        return deepcopy(self.host), self.files()

    def restore(self, snapshot):
        self.host, files = snapshot
        for path in self.root.iterdir():
            path.unlink()
        for name, data in files.items():
            (self.root / name).write_bytes(data)

    def held(self, candidate=None):
        before = self.files(), self.host.head, self.host.effects, self.device.record
        for _ in range(2):
            with self.assertRaises(Hold):
                self.restart()
            for action in (lambda: self.app.read("a"), self.app.forget,
                           lambda: self.app.publish(self.host.head),
                           lambda: self.app.backup("b")):
                with self.assertRaises(Hold):
                    action()
            if candidate is not None:
                with self.assertRaises(Hold):
                    self.app.admit("a", candidate)
            self.assertEqual(before, (self.files(), self.host.head,
                                      self.host.effects, self.device.record))

    def stop(self, event):
        self.host.stop = event
        with self.assertRaises(Interrupted):
            self.app.forget()

    def complete(self, expected_effects=1):
        for _ in range(2):
            self.restart()
            self.assertEqual(self.app.identities("a"), {"keeper"})
            self.app.admit("b", self.other)
            self.assertEqual(self.host.effects, expected_effects)

    def test_rollback_matrix_covers_both_complete_traces(self):
        for operation, effects in (("forget", 1), ("retire", 2)):
            self.host.events.clear()
            getattr(self.app, operation)()
            self.assertEqual(self.host.events, rollback_cuts(operation))
            self.complete(expected_effects=effects)

    def test_paired_rollback_control_and_protection(self):
        old = self.snapshot()
        self.app.forget()
        self.complete()
        self.restore(old)
        local = Experiment(self.root, self.host)
        self.assertIn("target", local.identities("a"))
        self.assertIn("recommendation", local.read("a"))
        self.held()

    def test_lost_acknowledgment(self):
        original = self.files()["a"]
        self.stop("effect.publish.after")
        path = self.root / "a"
        after = decode(path.read_bytes())
        for evidence in (None, original, encode(dict(after, receipt="wrong")),
                         encode(dict(after, records=[]))):
            with self.subTest(evidence_missing=evidence is None):
                if evidence is None:
                    path.unlink()
                else:
                    path.write_bytes(evidence)
                self.held()
        del after["receipt"]
        path.write_bytes(encode(after))
        self.held()

    def test_swapped_inventory_before_finalization(self):
        self.stop("intent.local.after")
        (self.root / "job").write_bytes(b"foreign")
        self.held()

    def test_pending_rollback_after_local_commit(self):
        old = self.snapshot()
        self.stop("intent.local.after")
        self.restore(old)
        self.held()

    def test_foreign_or_missing_launch_authority(self):
        self.device.disconnect()
        for policy, device, writer in (
                (None, self.device, "writer"), (self.policy, None, "writer"),
                (self.policy, Witness(), "writer"), (self.policy, self.device, "other"),
                (Policy(self.device, "clone", self.root), self.device, "writer")):
            with self.assertRaises(Hold):
                Protected(self.root, self.host, policy, device, writer)
        self.device.available = False
        with self.assertRaises(Hold):
            self.open()
        self.device.available = True
        self.host.profile = None
        with self.assertRaises(Hold):
            self.open()

    def test_exclusion_disconnect_and_stale_reply(self):
        with self.assertRaises(Hold):
            self.open()
        stale = self.device.answer(self.app.lease, object(), None)
        with patch.object(self.device, "answer", return_value=stale):
            with self.assertRaises(Hold):
                self.app.forget()
        old = self.app
        self.restart()
        with self.assertRaises(Hold):
            old.publish(self.host.head)
        self.app.forget()
        self.complete()

    def test_disconnect_at_replacement(self):
        def unplug(event):
            if event == "effect.publish.before":
                self.device.disconnect()
        with patch.object(self.host, "event", unplug):
            with self.assertRaises(Hold):
                self.app.forget()
        self.assertEqual(self.host.effects, 0)
        self.held()

    def test_one_update_left(self):
        self.device.limit = self.host.head.serial + 1
        with self.assertRaises(Hold):
            self.app.forget()
        self.assertEqual(self.host.effects, 0)
        self.restart()
        self.assertIn("target", self.app.identities("a"))

    def test_revoked_cleanup(self):
        def unplug(event):
            if event == "cleanup.job.before":
                self.device.disconnect()
        with patch.object(self.host, "event", unplug):
            with self.assertRaises(Hold):
                self.app.forget()
        self.assertTrue((self.root / "job").exists())
        self.complete()

    def test_full_device(self):
        self.device.limit = self.host.head.serial
        with self.assertRaises(Hold):
            self.app.forget()
        self.assertEqual(self.host.effects, 0)
        self.restart()
        self.assertIn("target", self.app.identities("a"))

    def test_pending_request_is_exclusive_and_idempotent(self):
        self.stop("intent.reserve.after")
        request = self.device.record.pending
        self.device.reserve(self.app.lease, request)
        with self.assertRaises(Hold):
            self.device.reserve(self.app.lease, replace(request, operation="other"))
        self.held()

    def test_unknown_checkpoint(self):
        head = self.host.head
        for candidate in (replace(head, serial=head.serial + 2),
                          replace(head, commitment="fork"), None):
            self.host.head = candidate
            self.held()

    def test_copied_profile_on_other_installation(self):
        self.device.disconnect()
        with TemporaryDirectory() as copy:
            for name, data in self.files().items():
                (Path(copy) / name).write_bytes(data)
            with self.assertRaises(Hold):
                Protected(Path(copy), deepcopy(self.host), self.policy, self.device, "writer")

    def test_swapped_valid_job(self):
        self.stop("intent.reserve.before")
        first = self.files()["job"]
        self.restart()
        self.stop("intent.local.after")
        (self.root / "job").write_bytes(first)
        self.held()

    def test_rotation(self):
        self.app.forget()
        old = self.app.backup("a")
        self.app.retire()
        self.restart()
        with self.assertRaises(Hold):
            self.app.admit("a", old)
        self.app.admit("b", self.other)


def interruption(event, outcome):
    def run(self):
        self.stop(event)
        if outcome == "held":
            self.held()
        elif outcome == "uncommitted":
            self.restart()
            self.assertIn("target", self.app.identities("a"))
            self.assertEqual(self.host.effects, 0)
            self.app.forget()
            self.complete()
        else:
            self.complete()
    return run


# Each cut gets a new empty namespace. Outcomes specify the expected recovery
# before and after each boundary, independently of the implementation.
for phase in ("intent", "ack"):
    for stage, before, after in (
            ("reserve", "uncommitted" if phase == "intent" else "done", "held"),
            ("reservation", "held", "held"),
            ("local", "held", "done"),
            ("finalize", "done", "held" if phase == "intent" else "done"),
            ("readback", "held" if phase == "intent" else "done",
             "held" if phase == "intent" else "done")):
        for side, result in (("before", before), ("after", after)):
            cut = ".".join((phase, stage, side))
            setattr(Recovery, "test_" + cut.replace(".", "_"), interruption(cut, result))

Recovery.test_before_effect = interruption("effect.publish.before", "held")
Recovery.test_after_effect = interruption("effect.publish.after", "done")

def rollback_cuts(operation):
    """Expected trace, independent of the events emitted by the simulator."""
    def pair(name):
        return [name + ".before", name + ".after"]

    def write(name):
        return [cut for step in ("write", "flush", "publish", "directory")
                for cut in pair(name + "." + step)]

    def publication(phase):
        return (write(phase) + [phase + ".anchor.before"]
                + [cut for step in ("reserve", "reservation", "local", "finalize", "readback")
                   for cut in pair(phase + "." + step)]
                + [phase + ".anchor.after"])

    cuts = write("inventory")
    if operation == "retire":
        cuts += write("preserve") + write("replacement")
    cuts += publication("intent")
    effect = write("effect")
    effect.insert(effect.index("effect.publish.after"), "effect.dispatch.after")
    cuts += effect + publication("ack") + ["cleanup.before"]
    for name in ("job", "preserved", "stage", "replacement"):
        cuts += pair("cleanup." + name)
    return cuts + ["cleanup.after"]


def paired_rollback(operation, cuts, index):
    def run(self):
        if operation == "retire":
            self.app.forget()
            self.complete()
        self.host.events.clear()
        before = self.snapshot()
        backup = self.app.backup("a")
        witness = self.device.record
        self.host.stop = cuts[index]
        with self.assertRaises(Interrupted):
            getattr(self.app, operation)()
        self.assertEqual(self.host.events, cuts[:index + 1])

        # Roll back files AND the host checkpoint. Only the simulated
        # independent witness and installation policy survive this restore.
        prior_effects = before[0].effects
        self.restore(before)
        local = Experiment(self.root, self.host)
        local.admit("a", backup)
        if operation == "forget":
            self.assertIn("target", local.identities("a"))
            self.assertIn("recommendation", local.read("a"))

        if index < cuts.index("intent.reserve.after"):
            # No independent reservation happened. Losing preflight work
            # must not make the original, current host inaccessible.
            self.assertEqual(self.device.record, witness)
            for _ in range(2):
                self.restart()
                self.app.admit("a", backup)
                self.app.admit("b", self.other)
                self.assertEqual(self.host.effects, prior_effects)
        else:
            self.assertNotEqual(self.device.record, witness)
            self.held(backup)
    return run


for operation in ("forget", "retire"):
    cuts = rollback_cuts(operation)
    for index, cut in enumerate(cuts):
        name = "test_rollback_" + operation + "_" + cut.replace(".", "_")
        if hasattr(Recovery, name):
            raise ValueError("duplicate rollback case: " + name)
        setattr(Recovery, name, paired_rollback(operation, cuts, index))


if __name__ == "__main__":
    unittest.main()
