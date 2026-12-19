"""Regression exercises for the proposed model only. No customer data or I/O."""
from dataclasses import replace
import unittest
from unittest.mock import patch

from erasure_model import (
    Checkpoint, Decision, Hold, Item, Manifest, Scope, Session, Workspace,
)


SCOPE = Scope("account", "profile", "lineage")
TARGET = Session(SCOPE, "target", "one")
KEEPER = Session(SCOPE, "keeper", "one")
SURVIVORS = (Item("metadata", (KEEPER,)), Item("replay", (KEEPER,)))
OWNERS = ("metadata", "organization", "events", "replay", "image", "observation",
          "recommendation", "staging", "cache", "late-output")
ORIGINAL = SURVIVORS + tuple(Item(owner, (TARGET,)) for owner in OWNERS)


def fixture(items=ORIGINAL):
    checkpoint = Checkpoint(SCOPE)
    return Workspace(checkpoint, checkpoint, Manifest(checkpoint, items))


def finish(state):
    for _ in range(len(ORIGINAL) + 10):
        if state.job is None:
            return state
        state = state.step()
    raise AssertionError("did not settle")


class AdmissionTests(unittest.TestCase):
    def test_decisions_for_both_deletion_triggers(self):
        start = fixture()
        for trigger, job in (("forget", start.forget(TARGET)),
                             ("expiry", start.expire(TARGET, archived_days=30))):
            with self.subTest(trigger=trigger):
                self.assertEqual(job.job.trigger, trigger)
                clean = finish(job)
                current = clean.live
                old = start.backup()
                fork = finish(start.forget(TARGET)).live
                conflicting_target = finish(start.forget(KEEPER)).live
                foreign = replace(SCOPE, profile="other")
                retired = replace(current.checkpoint, epoch=0)
                mixed = Item("recommendation", (KEEPER, TARGET))
                cases = [
                    (current, Decision.CONTINUE),
                    (old, Decision.REJECT),
                    (replace(old, complete=False), Decision.REJECT),
                    (replace(old, verified=False), Decision.ISOLATE),
                    (replace(old, version=2), Decision.ISOLATE),
                    (replace(old, checkpoint=Checkpoint(foreign)), Decision.ISOLATE),
                    (replace(current, checkpoint=retired), Decision.REJECT),
                    (replace(current, complete=False), Decision.ISOLATE),
                    (replace(current, items=(mixed,), complete=False), Decision.REJECT),
                    (fork, Decision.ISOLATE),
                    (conflicting_target, Decision.REJECT),
                    (finish(clean.forget(KEEPER)).live, Decision.ISOLATE),
                ]
                for candidate, expected in cases:
                    with self.subTest(outcome=expected, candidate=candidate):
                        live = clean
                        installed = replace(clean, live=candidate)
                        for _ in range(2):
                            live = live.restart()
                            installed = installed.restart()
                            self.assertEqual(live.review(candidate), expected)
                            self.assertEqual(installed.review(candidate), expected)
                            self.assertEqual(live.open(), SURVIVORS)
                            if expected is Decision.CONTINUE:
                                self.assertIsNotNone(live.restore(candidate).fence)
                                self.assertEqual(installed.open(), SURVIVORS)
                            else:
                                with self.assertRaises(Hold):
                                    live.restore(candidate)
                                with self.assertRaises(Hold):
                                    installed.open()

    def test_isolated_candidate_never_opens_destination(self):
        clean = finish(fixture().forget(TARGET))
        with patch.object(Workspace, "open") as normal_open:
            for copy in (fixture().live, replace(clean.live, verified=False)):
                with self.assertRaises(Hold):
                    clean.restore(copy)
            normal_open.assert_not_called()

    def test_expiry_requires_eligibility(self):
        start = fixture()
        for days in (None, 29):
            with self.assertRaises(Hold):
                start.expire(TARGET, archived_days=days)
        with self.assertRaises(Hold):
            start.expire(TARGET, archived_days=50, threshold=0)
        for field in ("active", "finalizing", "protected"):
            guarded = replace(start, **{field: frozenset({TARGET})})
            with self.assertRaises(Hold):
                guarded.expire(TARGET, archived_days=30)

    def test_authority_and_interruption_override_a_candidate(self):
        start = fixture()
        pending = start.expire(TARGET, archived_days=31).step()
        clean = finish(pending)
        restoring = clean.restore(clean.backup())
        for state in (pending, pending.step(), restoring, restoring.step(),
                      replace(clean, anchor=None), replace(clean, ledger=start.anchor),
                      replace(clean, key_available=False), replace(clean, capacity=False)):
            for _ in range(2):
                state = state.restart()
                for copy in (start.live, clean.live):
                    self.assertEqual(state.review(copy), Decision.ISOLATE)
                    with self.assertRaises(Hold):
                        state.restore(copy)


class RecoveryTests(unittest.TestCase):
    def assert_held(self, state):
        for action in (state.open, state.backup, lambda: state.publish(state, SURVIVORS[1]),
                       lambda: state.forget(KEEPER), lambda: state.restore(state.live)):
            with self.assertRaises(Hold):
                action()

    def test_clean_backup_and_restore_keep_unrelated_history(self):
        start = fixture()
        clean = finish(start.forget(TARGET))
        self.assertEqual(clean.open(), SURVIVORS)
        self.assertEqual(clean.anchor.erased, frozenset({TARGET}))
        with self.assertRaises(Hold):
            clean.restore(start.backup())
        # Even an older set without the target predates the decision.
        with self.assertRaises(Hold):
            clean.restore(fixture(SURVIVORS).backup())
        self.assertEqual(finish(clean.restore(clean.backup())).open(), SURVIVORS)
        self.assertEqual(clean.restart().restart().open(), SURVIVORS)
        self.assertEqual(clean.publish(clean, SURVIVORS[1]), SURVIVORS[1])

    def test_current_checkpoint_cannot_launder_any_old_owner(self):
        clean = finish(fixture().forget(TARGET))
        drill = tuple(i for i in ORIGINAL if i.owner in
                      ("metadata", "observation", "replay", "recommendation")
                      and TARGET in i.refs)
        self.assertEqual(len(drill), 4)
        mixed = Item("recommendation", (KEEPER, TARGET))
        for extra in [(i,) for i in ORIGINAL if TARGET in i.refs] + [drill, (mixed,)]:
            with self.subTest(extra=extra):
                poisoned = replace(clean.live, items=SURVIVORS + extra)
                with self.assertRaises(Hold):
                    clean.restore(poisoned)
                dirty = replace(clean, live=poisoned)
                self.assert_held(dirty.restart().restart())
                with self.assertRaises(Hold):
                    clean.publish(clean, extra[0])

    def test_generation_and_profile_are_part_of_the_binding(self):
        clean = finish(fixture().forget(TARGET))
        new = replace(TARGET, generation="two")
        reused = SURVIVORS + (Item("metadata", (new,)), Item("replay", (new,)))
        current = replace(clean, live=replace(clean.live, items=reused))
        self.assertEqual(current.open(), reused)
        with self.assertRaises(Hold):
            current.forget(TARGET)
        self.assertEqual(finish(current.forget(new)).anchor.erased, {TARGET, new})
        for bad in (TARGET, replace(new, generation=""), replace(new, generation="other")):
            item = Item("replay", (bad,))
            self.assert_held(replace(current, live=replace(current.live, items=reused + (item,))))
        for field in ("account", "profile", "lineage"):
            scope = replace(SCOPE, **{field: "different"})
            foreign = replace(TARGET, scope=scope)
            cp = Checkpoint(scope)
            other = Workspace(cp, cp, Manifest(cp, (Item("metadata", (foreign,)),)))
            self.assertEqual(other.open(), other.live.items)
            with self.assertRaises(Hold):
                clean.restore(other.backup())
            with self.assertRaises(Hold):
                clean.publish(clean, Item("cache", (foreign,)))

    def test_ineligible_or_mixed_data_prevents_preparation(self):
        for flag in ("active", "finalizing", "protected"):
            state = replace(fixture(), **{flag: frozenset({TARGET})})
            with self.assertRaises(Hold):
                state.forget(TARGET)
        mixed = fixture(ORIGINAL + (Item("recommendation", (KEEPER, TARGET)),))
        with self.assertRaises(Hold):
            mixed.forget(TARGET)
        self.assertEqual(mixed.anchor.erased, set())
        self.assertEqual(mixed.open()[-1].refs, (KEEPER, TARGET))

    def test_crash_and_retry_at_each_erasure_boundary(self):
        start = fixture()
        for prepared in (start.forget(TARGET), start.expire(TARGET, archived_days=30)):
            with self.subTest(trigger=prepared.job.trigger):
                self.check_erasure(start, prepared)

    def check_erasure(self, start, prepared):
        self.assert_held(prepared)
        self.assertEqual(prepared.restart().open(), ORIGINAL)
        self.assertEqual(prepared.live, start.live)
        state = prepared.step()
        counts = []
        while state.job:
            self.assertLess(len(counts), 30)
            self.assert_held(state)
            counts.append(len(state.live.items))
            recovered = finish(state.restart())
            self.assertEqual(recovered.open(), SURVIVORS)
            self.assertEqual(recovered.anchor.erased, {TARGET})
            self.assertEqual(recovered.anchor.sequence, 2)
            self.assertEqual(recovered.restart().open(), SURVIVORS)
            state = state.step()
        self.assertEqual(set(counts), set(range(len(SURVIVORS), len(ORIGINAL) + 1)))
        self.assertEqual(state.open(), SURVIVORS)

    def test_restore_fence_and_late_results(self):
        start = fixture()
        prior = fixture(SURVIVORS).backup()
        restoring = start.restore(prior)
        installed = restoring.step()
        self.assertEqual(installed.live, prior)
        for state in (restoring, installed):
            self.assert_held(state)
            self.assertEqual(finish(state.restart()).open(), SURVIVORS)
            damaged = replace(state, live=replace(state.live, complete=False))
            with self.assertRaises(Hold):
                damaged.step()
        after = finish(installed)
        for state in (after, start.restart(), finish(start.forget(TARGET))):
            with self.assertRaises(Hold):
                state.publish(start, SURVIVORS[1])
        with self.assertRaises(Hold):
            replace(start, finalizing=frozenset({KEEPER})).restore(prior)

    def test_authority_and_inventory_faults_never_default_to_empty(self):
        start = fixture()
        committed = start.forget(TARGET).step()
        clean = finish(committed)
        fork = finish(start.forget(KEEPER))
        for state in (replace(clean, ledger=start.ledger), replace(clean, ledger=fork.ledger),
                      replace(clean, anchor=None), replace(clean, ledger=None),
                      replace(clean, key_available=False), replace(clean, capacity=False),
                      replace(committed, job=None), replace(committed.step(), job=None)):
            self.assert_held(state.restart())
        for changes in (dict(version=2), dict(complete=False), dict(verified=False),
                        dict(items=(Item("unknown", (KEEPER,)),)), dict(items=(Item("cache", ()),))):
            bad = replace(clean.live, **changes)
            self.assert_held(replace(clean, live=bad))
            with self.assertRaises(Hold):
                clean.restore(bad)
        for fault in (dict(capacity=False), dict(key_available=False), dict(ledger=fork.ledger),
                      dict(live=replace(committed.live, items=SURVIVORS))):
            broken = replace(committed, **fault)
            with self.assertRaises(Hold):
                broken.step()
            self.assert_held(broken)

    def test_coordinated_replacement_cannot_drop_unrelated_data(self):
        start = fixture()
        missing_replay = fixture(ORIGINAL[:1] + ORIGINAL[2:]).backup()
        prepared = start.forget(TARGET)
        for state in (prepared, prepared.step(), prepared.step().step()):
            changed = replace(state, live=missing_replay,
                              job=replace(state.job, before=missing_replay))
            self.assert_held(changed.restart())
            with self.assertRaises(Hold):
                changed.step()
            self.assert_held(replace(state, job=None).restart())

    def test_restore_cannot_substitute_another_valid_set(self):
        start = fixture()
        selected = fixture(SURVIVORS).backup()
        ready = start.restore(selected)
        for state in (ready, ready.step()):
            changed = replace(state, live=start.live,
                              job=replace(state.job, candidate=start.backup()))
            with self.assertRaises(Hold):
                changed.restart().step()
            self.assert_held(replace(state, job=None).restart())

    def test_equal_sequence_and_target_do_not_prove_same_decision(self):
        start = fixture()
        first = finish(start.forget(TARGET))
        second = finish(start.forget(TARGET))
        self.assertEqual(first.anchor.sequence, second.anchor.sequence)
        self.assertEqual(first.anchor.erased, second.anchor.erased)
        self.assert_held(replace(first, ledger=second.ledger))
        with self.assertRaises(Hold):
            first.restore(second.backup())
        with self.assertRaises(Hold):
            replace(first, anchor=second.anchor, ledger=second.ledger).open()

    def test_missing_authorization_or_unknown_evidence_preserves_inputs(self):
        start = fixture()
        with self.assertRaises(Hold):
            start.forget(TARGET, authorized=False)
        for item in (Item("metadata", (TARGET,)), Item("metadata", (TARGET, KEEPER)),
                     Item("metadata", (replace(TARGET, generation="other"),)),
                     Item("observation", (replace(TARGET, scope=replace(SCOPE, profile="x")),))):
            self.assert_held(fixture(ORIGINAL + (item,)))
        for state in (start.forget(TARGET), start.forget(TARGET).step(),
                      start.restore(start.backup()), start.restore(start.backup()).step()):
            for changes in (dict(active={TARGET}), dict(finalizing={TARGET}),
                            dict(protected={TARGET}), dict(key_available=False),
                            dict(capacity=False)):
                with self.assertRaises(Hold):
                    replace(state, **changes).step()
        self.assertEqual(start.open(), ORIGINAL)

    def test_output_admission_requires_retained_sources_and_current_lease(self):
        start = fixture()
        clean = finish(start.forget(TARGET))
        for owner in ("replay", "cache", "recommendation", "late-output"):
            fresh = Item(owner, (KEEPER,))
            self.assertEqual(clean.publish(clean, fresh), fresh)
            with self.assertRaises(Hold):
                clean.publish(start, fresh)
            with self.assertRaises(Hold):
                clean.publish(clean, Item(owner, (KEEPER, TARGET)))
        with self.assertRaises(Hold):
            clean.publish(clean, Item("metadata", (replace(TARGET, generation="two"),)))

    def test_restore_and_forget_cannot_cross_each_others_fences(self):
        start = fixture()
        ready = start.restore(start.backup())
        newer = finish(start.forget(TARGET))
        for phase in (ready, ready.step()):
            for action in (lambda: phase.forget(TARGET), lambda: phase.publish(start, SURVIVORS[1]),
                           lambda: replace(phase, anchor=newer.anchor, ledger=newer.ledger).step()):
                with self.assertRaises(Hold):
                    action()
        for state in (start.forget(TARGET), start.forget(TARGET).step()):
            with self.assertRaises(Hold):
                state.restore(start.backup())
        self.assertEqual(finish(finish(ready).forget(TARGET)).open(), SURVIVORS)

if __name__ == "__main__":
    unittest.main()
