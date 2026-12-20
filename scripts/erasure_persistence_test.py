"""Disposable tests for ADR 0145. Never open a real profile or credential store."""
from contextlib import ExitStack
from dataclasses import replace
from pathlib import Path
from tempfile import TemporaryDirectory
import time
import errno
from unittest.mock import Mock, call, patch
import unittest

from erasure_model import Hold
from erasure_model_test import fixture, finish, TARGET, SURVIVORS
from erasure_persistence import (
    Authority, Experiment, Interrupted, MAX_BYTES, decode, encode, unwrap,
)


class PersistenceTests(unittest.TestCase):
    def fresh(self):
        if hasattr(self, "directory"):
            self.directory.cleanup()
        self.directory = TemporaryDirectory()
        self.root = Path(self.directory.name)
        self.os = Authority()
        self.store = Experiment(self.root, self.os)
        self.store.enroll()

    def setUp(self):
        self.addCleanup(lambda: self.directory.cleanup())
        self.fresh()

    def restart(self):
        self.store = Experiment(self.root, self.os)
        self.store.recover()

    def check_clean(self):
        oracle = finish(fixture().forget(TARGET))
        self.assertEqual(oracle.open(), SURVIVORS)
        self.assertEqual(self.store.read("a"), [i.owner for i in oracle.open()])
        self.assertNotIn("target", self.store.identities("a"))

    def test_enrollment_requires_available_authority_before_writing(self):
        with TemporaryDirectory() as directory:
            root = Path(directory)
            unavailable = Authority(read_error=True)
            with self.assertRaises(Hold):
                Experiment(root, unavailable).enroll()
            self.assertEqual(list(root.iterdir()), [])
            self.assertIsNone(unavailable.head)

    def test_enrollment_interruptions(self):
        stages = self.os.events.copy()
        self.assertIn("enroll.anchor.after", stages)
        for stage in stages:
            with self.subTest(stage=stage), TemporaryDirectory() as directory:
                root = Path(directory)
                authority = Authority(stop=stage)
                with self.assertRaises(Interrupted):
                    Experiment(root, authority).enroll()
                head = authority.head
                for _ in range(2):
                    reopened = Experiment(root, authority)
                    if stage == "enroll.anchor.after":
                        reopened.recover()
                        self.assertIn("target", reopened.identities("a"))
                        self.assertIn("target", reopened.identities("b"))
                    else:
                        with self.assertRaises(Hold):
                            reopened.recover()
                    self.assertIs(authority.head, head)
        print("enrollment", len(stages), "interruption points")

    def test_other_lineage_survives_rewrap_and_can_retire_independently(self):
        self.store.forget()
        saved = self.store.backup("b")
        key = unwrap(self.os.head.key, "b", self.store.state()["b"]["wrapped"])
        self.os.now = 20
        self.store.retire()
        self.restart()
        self.store.admit("b", saved)
        self.assertEqual(unwrap(self.os.head.key, "b", self.store.state()["b"]["wrapped"]), key)
        clean = self.store.backup("a")
        self.os.now = self.store.state()["b"]["deadline"]
        with self.assertRaises(Hold):
            self.store.backup("b")
        self.store.retire("b")
        self.restart()
        self.assertIn("target", self.store.identities("b"))
        self.store.admit("a", clean)
        with self.assertRaises(Hold):
            self.store.admit("b", saved)

    def test_blocked_restore_never_reaches_normal_owners(self):
        # Count attempted calls, including ones the underlying store would deny.
        old = self.store.backup("a")
        unrelated = self.store.backup("b")
        self.store.forget()
        head = self.os.head
        snapshot = {p.name: p.read_bytes() for p in self.root.iterdir()}

        def probes(store):
            owners = Mock()
            owners.read.side_effect = lambda: store.read("a")
            owners.write.side_effect = store.forget
            owners.evaluate.return_value = "synthetic recommendation"
            owners.publish.side_effect = lambda: store.publish(head)
            return owners

        for job in (fixture().forget(TARGET), fixture().expire(TARGET, archived_days=30)):
            clean = finish(job)
            installing = clean.restore(clean.live)
            stale = replace(clean, live=job.live)
            uncertain = replace(clean, live=replace(clean.live, verified=False))
            for blocked in (stale, uncertain, job.step(), installing, installing.step(),
                            replace(clean, ledger=job.ledger), replace(clean, anchor=None)):
                for _ in range(2):
                    blocked = blocked.restart()
                    store = Experiment(self.root, self.os)
                    owners = probes(store)
                    for action in (owners.read, owners.write, owners.evaluate, owners.publish):
                        with self.assertRaises(Hold):
                            blocked.dispatch(blocked, action)
                    self.assertEqual(owners.mock_calls, [])
                    self.assertIs(self.os.head, head)
                    self.assertEqual(snapshot, {p.name: p.read_bytes() for p in self.root.iterdir()})

            # A separate rejected backup cannot poison a valid installed set.
            for _ in range(2):
                previous = clean
                clean = clean.restart()
                self.restart()
                owners = probes(self.store)
                with self.assertRaises(Hold):
                    clean.restore(job.live)
                with ExitStack() as stack:
                    spies = {name: stack.enter_context(
                        patch.object(self.store, name, wraps=getattr(self.store, name)))
                        for name in ("_read", "_write", "backup", "read", "publish")}
                    with self.assertRaises(Hold):
                        self.store.admit("a", old)
                    self.assertIs(self.os.head, head)
                    self.assertEqual(snapshot, {p.name: p.read_bytes() for p in self.root.iterdir()})
                    # Only the authenticated checkpoint may be inspected.
                    self.assertEqual(spies.pop("_read").call_args_list, [call(head.selected)])
                    for spy in spies.values():
                        spy.assert_not_called()
                with self.assertRaises(Hold):
                    clean.dispatch(previous, owners.publish)
                self.assertEqual(owners.mock_calls, [])
                self.assertEqual(clean.dispatch(clean, owners.read), ["metadata", "replay"])
                self.assertEqual(clean.dispatch(clean, owners.evaluate), "synthetic recommendation")
                clean.dispatch(clean, owners.publish)
                self.store.admit("b", unrelated)

    def test_lineages_and_stale_backup(self):
        old = self.store.backup("a")
        unrelated = self.store.backup("b")
        lease = self.os.head
        self.store.forget()
        self.restart()
        self.restart()
        self.check_clean()
        self.store.admit("b", unrelated)
        self.store.admit("a", self.store.backup("a"))
        with self.assertRaises(Hold):
            self.store.admit("a", old)
        with self.assertRaises(Hold):
            self.store.admit("a", unrelated)
        with self.assertRaises(Hold):
            self.store.publish(lease)
        with self.assertRaises(Hold):
            self.store.forget()

    def test_canonical_bounded_decode(self):
        self.assertEqual(decode(encode({"x": 7})), {"x": 7})
        for invalid in (b'{"x":1,"x":2}', b'{ "x":1}', b'NaN', b'\xff',
                        b'[' * 2000, b'0' * (MAX_BYTES + 1)):
            with self.assertRaises(Hold):
                decode(invalid)

    def test_authority_and_slot_faults(self):
        old = self.store.slot.read_bytes()
        self.store.forget()
        current = self.store.slot.read_bytes()
        for bad in (old, current[:-1], b'x' * (MAX_BYTES + 1)):
            self.store.slot.write_bytes(bad)
            with self.assertRaises(Hold):
                self.restart()
        self.store.slot.write_bytes(current)
        for fault in ("locked", "read_error"):
            setattr(self.os, fault, True)
            with self.assertRaises(Hold):
                self.restart()
            setattr(self.os, fault, False)
        self.os.head = None
        with self.assertRaises(Hold):
            self.restart()
        with self.assertRaises(Hold):
            self.store.enroll()

    def test_pending_inventory_and_interleaving(self):
        self.os.stop = "intent.anchor.after"
        with self.assertRaises(Interrupted):
            self.store.forget()
        for action in (lambda: self.store.backup("a"), self.store.forget,
                       lambda: self.store.publish(self.os.head)):
            with self.assertRaises(Hold):
                action()
        self.os.busy = True
        with self.assertRaises(Hold):
            self.restart()
        self.os.busy = False
        job = self.root / "job"
        original = job.read_bytes()
        job.unlink()
        with self.assertRaises(Hold):
            self.restart()
        job.write_bytes(original[::-1])
        with self.assertRaises(Hold):
            self.restart()
        self.assertEqual(self.os.effects, 0)

    def assert_held_without_writes(self):
        def snapshot():
            return (self.os.head, self.os.undispatched, self.os.effects,
                    {path.name: path.read_bytes() for path in self.root.iterdir()})

        before = snapshot()
        with patch("os.replace", side_effect=AssertionError("unexpected publication")):
            for _ in range(2):
                with self.assertRaises(Hold):
                    self.restart()
                with self.assertRaises(Hold):
                    self.store.read("a")
                self.assertEqual(snapshot(), before)

    def test_restored_preimage_cannot_repeat_an_unacknowledged_effect(self):
        for operation, options in (("forget", {}), ("forget", {"transactional": False}),
                                   ("retire", {})):
            with self.subTest(operation=operation, options=options):
                self.fresh()
                owner = self.root / "a"
                before = owner.read_bytes()
                self.os.stop = "effect.publish.after"
                with self.assertRaises(Interrupted):
                    getattr(self.store, operation)(**options)
                self.assertEqual(self.os.effects, 1)
                self.assertNotEqual(owner.read_bytes(), before)
                owner.write_bytes(before)
                self.assert_held_without_writes()

    def test_crash_matrix(self):
        for operation in ("forget", "retire"):
            self.fresh()
            if operation == "retire":
                self.store.forget()
            self.os.events.clear()
            getattr(self.store, operation)()
            stages = self.os.events.copy()
            self.assertIn("intent.anchor.after", stages)
            self.assertIn("effect.publish.after", stages)
            self.assertIn("ack.anchor.after", stages)
            self.assertIn("cleanup.after", stages)
            self.assertEqual(len(stages), len(set(stages)))
            for index, stage in enumerate(stages):
                with self.subTest(operation=operation, stage=stage):
                    self.fresh()
                    if operation == "retire":
                        self.store.forget()
                    other = self.store.backup("b")
                    before = self.store.backup("a")
                    effects = self.os.effects
                    self.os.stop = stage
                    with self.assertRaises(Interrupted):
                        getattr(self.store, operation)()
                    if stage == "effect.dispatch.after":
                        self.assertEqual(self.os.effects, effects)
                        self.assert_held_without_writes()
                        continue
                    self.restart()
                    self.restart()
                    self.store.admit("b", other)
                    if index < stages.index("intent.anchor.after"):
                        self.store.admit("a", before)
                        self.assertEqual(self.os.effects, effects)
                    else:
                        self.check_clean()
                        self.assertEqual(self.os.effects, effects + 1)
                        with self.assertRaises(Hold):
                            self.store.admit("a", before)
            print(operation, len(stages), "interruption points")

    def test_valid_fork_wrong_key_and_unknown_namespace(self):
        old = self.os.head
        original = self.store.slot.read_bytes()
        self.store.forget()
        current = self.os.head
        fresh = self.store.slot.read_bytes()
        # Build an independently valid alternate history from the same baseline.
        self.fresh()
        self.os.head = old
        self.store.slot.write_bytes(original)
        self.store.forget()
        self.assertEqual(self.os.head.serial, current.serial)
        self.assertNotEqual(self.os.head.commitment, current.commitment)
        self.store.slot.write_bytes(fresh)
        with self.assertRaises(Hold):
            self.restart()
        self.os.head = replace(current, key=b"x" * 32)
        with self.assertRaises(Hold):
            self.restart()
        with TemporaryDirectory() as legacy:
            path = Path(legacy)
            (path / "session").write_bytes(b"legacy")
            with self.assertRaises(Hold):
                Experiment(path, Authority()).enroll()

    def test_reused_id_and_substituted_backup(self):
        self.store.forget()
        self.store.retire()
        saved = self.store.backup("a")
        changed = decode(saved)
        changed["records"].append(["target", 2, "metadata"])
        with self.assertRaises(Hold):
            self.store.admit("a", encode(changed))
        (self.root / "a").write_bytes(encode(changed))
        with self.assertRaises(Hold):
            self.restart()
        self.fresh()
        self.store.forget()
        self.os.stop = "intent.anchor.after"
        with self.assertRaises(Interrupted):
            self.store.retire()
        self.os.locked = True
        with self.assertRaises(Hold):
            self.restart()
        self.os.locked = False
        replacement = self.root / "replacement"
        candidate = replacement.read_bytes()
        replacement.write_bytes(self.store._read("preserved"))
        with self.assertRaises(Hold):
            self.restart()
        replacement.write_bytes(candidate)
        self.restart()
        self.store.admit("a", candidate)

    def test_no_new_admission_during_cleanup_or_full_disk(self):
        self.os.stop = "intent.anchor.after"
        with self.assertRaises(Interrupted):
            self.store.forget()
        self.os.capacity = 1
        with self.assertRaises(Hold):
            self.restart()
        self.assertEqual(self.os.effects, 0)
        self.os.capacity = 10 * MAX_BYTES
        self.os.stop = "ack.anchor.after"
        with self.assertRaises(Interrupted):
            self.restart()
        with self.assertRaises(Hold):
            self.store.retire()
        self.restart()
        self.check_clean()
        self.assertEqual(self.os.effects, 1)

    def test_missing_or_wrong_dispatch_evidence_holds_before_staging(self):
        self.os.stop = "intent.anchor.after"
        with self.assertRaises(Interrupted):
            self.store.forget()
        for proof in (None, "other-intent"):
            self.os.undispatched = proof
            self.assert_held_without_writes()

    def test_dispatch_proof_rechecked_after_staging(self):
        original = self.os.event

        def revoke(name):
            original(name)
            if name == "effect.publish.before":
                self.os.undispatched = None

        self.os.event = revoke
        with self.assertRaises(Hold):
            self.store.forget()
        self.assertEqual(self.os.effects, 0)
        self.assert_held_without_writes()

    def test_disk_full_during_acknowledgment_retries_only_the_acknowledgment(self):
        self.os.stop = "effect.publish.after"
        with self.assertRaises(Interrupted):
            self.store.forget()
        with patch("os.replace", side_effect=OSError(errno.ENOSPC, "no space")) as replace:
            with self.assertRaises(Hold):
                self.restart()
            replace.assert_called_once()
        self.restart()
        self.restart()
        self.check_clean()
        self.assertEqual(self.os.effects, 1)

    def test_filesystem_full_at_owner_dispatch_does_not_rearm_intent(self):
        self.os.stop = "intent.anchor.after"
        with self.assertRaises(Interrupted):
            self.store.forget()
        with patch("os.replace", side_effect=OSError(errno.ENOSPC, "no space")) as replace:
            with self.assertRaises(Hold):
                self.restart()
            replace.assert_called_once()
        self.assertEqual(self.os.effects, 0)
        self.assert_held_without_writes()

    def test_checkpoint_readback_failure_stops_effect(self):
        original = self.os.event

        def unavailable(name):
            original(name)
            if name == "intent.anchor.after":
                self.os.read_error = True

        self.os.event = unavailable
        with self.assertRaises(Hold):
            self.store.forget()
        self.assertEqual(self.os.effects, 0)
        self.os.read_error = False
        self.restart()
        self.check_clean()
        self.assertEqual(self.os.effects, 1)

    def test_old_rotation_receipt_cannot_prove_a_later_loose_removal(self):
        self.store.retire()
        self.assert_loose_hold(previous=1)

    def test_loose_owner_without_proof_holds(self):
        self.assert_loose_hold(previous=0)

    def assert_loose_hold(self, previous):
        self.os.stop = "effect.publish.after"
        with self.assertRaises(Interrupted):
            self.store.forget(transactional=False)
        for _ in range(2):
            with self.assertRaises(Hold):
                self.restart()
            with self.assertRaises(Hold):
                self.store.read("a")
        self.assertEqual(self.os.effects, previous + 1)

    def test_deadline_capacity_and_key_retirement(self):
        self.os.busy = True
        with self.assertRaises(Hold):
            self.store.forget()
        self.os.busy = False
        self.os.capacity = 1
        with self.assertRaises(Hold):
            self.store.forget()
        self.assertEqual(self.os.effects, 0)
        self.os.capacity = MAX_BYTES * 10
        self.store.forget()
        before = self.store.backup("a")
        old = self.store.state()["a"]["wrapped"]
        deadline = self.store.state()["a"]["deadline"]
        self.os.now = deadline - 1
        self.restart()
        self.check_clean()
        self.os.now = deadline
        with self.assertRaises(Hold):
            self.store.backup("a")
        self.os.now -= 1
        with self.assertRaises(Hold):
            self.store.backup("a")
        self.os.now += 1
        start = time.monotonic()
        self.store.retire()
        self.restart()
        print("retirement ms", round(1000 * (time.monotonic() - start), 2),
              "peak bytes", self.os.peak)
        self.check_clean()
        self.assertEqual(self.store.state()["a"]["tokens"], [])
        with self.assertRaises(Hold):
            unwrap(self.os.head.key, "a", old)
        with self.assertRaises(Hold):
            self.store.admit("a", before)


if __name__ == "__main__":
    unittest.main()
