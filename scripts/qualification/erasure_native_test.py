"""Controller tests. No native store calls, even on a developer machine."""
from subprocess import TimeoutExpired
from unittest import TestCase, main
from unittest.mock import patch

from erasure_native import MISSING, DIFFERENT, NO_ENTITLEMENT, exercise, hosted


SUMMARY = "stale-rejected, checkpoint-loss-held, key-loss-held, rollback-undetectable"


class Fake:
    def __init__(self):
        self.saved = {}

    def __call__(self, action, name, value):
        if action == "create":
            if name in self.saved:
                raise AssertionError("duplicate create")
            self.saved[name] = value
        elif name not in self.saved:
            return MISSING
        elif action == "read":
            return 0 if self.saved[name] == value else DIFFERENT
        elif action == "rotate":
            self.saved[name] = value
        elif action == "delete":
            del self.saved[name]
        else:
            raise AssertionError("invalid action")
        return 0


class ControllerTest(TestCase):
    def test_never_run_on_developer_account(self):
        with patch.dict("os.environ", {}, clear=True):
            self.assertFalse(hosted())
        with patch.dict("os.environ", {"GITHUB_ACTIONS": "true", "ORKWORKS_PROBE_RUNNER": "self-hosted"}):
            self.assertFalse(hosted())

    def test_round_trip_and_cleanup(self):
        fake = Fake()
        self.assertEqual(exercise(fake), SUMMARY)
        self.assertEqual(len(fake.saved), 0)

    def test_missing_key_checked_twice_without_reenrollment(self):
        fake = Fake()
        created, lost_reads = [], []

        def observed(op, name, value):
            if op == "create":
                created.append(name)
            status = fake(op, name, value)
            if op == "read" and status == MISSING and len(fake.saved) == 2 and name in created:
                lost_reads.append(name)
            return status

        self.assertEqual(exercise(observed), SUMMARY)
        self.assertEqual(len(set(created)), 4)
        self.assertEqual(lost_reads, [created[2], created[2]])
        self.assertEqual(len(fake.saved), 0)

    def test_missing_checkpoint_checked_twice_with_key_and_controls_intact(self):
        fake = Fake()
        created, reads = [], []

        def observed(op, name, value):
            if op == "create":
                created.append(name)
            status = fake(op, name, value)
            if len(created) == 4 and len(fake.saved) == 3 and op == "read":
                reads.append((created.index(name), status))
            return status

        exercise(observed)
        self.assertEqual(len(created), 4)
        self.assertEqual(len(set(created)), 4)
        self.assertEqual(reads, [(2, 0), (3, MISSING), (0, 0), (1, 0)] * 2)
        self.assertFalse(fake.saved)

    def test_checkpoint_loss_must_be_real_and_persist_across_both_reads(self):
        for reappear in (False, True):
            with self.subTest(reappear=reappear):
                fake = Fake()
                lost, missing_reads = None, 0

                def fault(op, name, value):
                    nonlocal lost, missing_reads
                    if op == "delete" and lost is None:
                        lost = name
                        if not reappear:
                            return 0  # The helper reported success but retained the item.
                    if op == "read" and name == lost and name not in fake.saved:
                        missing_reads += 1
                        if reappear and missing_reads == 2:
                            fake.saved[name] = value
                    return fake(op, name, value)

                with self.assertRaisesRegex(RuntimeError, "missing fixture checkpoint"):
                    exercise(fault)
                self.assertFalse(fake.saved)

    def test_failed_checkpoint_delete_preserves_a_foreign_replacement(self):
        fake = Fake()
        foreign = None

        def replaced(op, name, value):
            nonlocal foreign
            if op == "delete" and foreign is None:
                foreign = name
                fake.saved[name] = b"foreign"
                raise TimeoutExpired("delete", 1)
            return fake(op, name, value)

        with self.assertRaisesRegex(RuntimeError, "disposable credential cleanup failed"):
            exercise(replaced)
        self.assertEqual(fake.saved, {foreign: b"foreign"})

    def test_key_reappearing_on_second_read_fails_and_cleans_remaining_entries(self):
        fake = Fake()
        lost_reads = 0
        lost = None

        def track(op, name, value):
            nonlocal lost, lost_reads
            if op == "delete" and len(fake.saved) == 3:
                lost = name
            status = fake(op, name, value)
            if op == "read" and name == lost and status == MISSING:
                lost_reads += 1
                if lost_reads == 2:
                    return 0
            return status

        with self.assertRaises(RuntimeError):
            exercise(track)
        self.assertEqual(lost_reads, 3)  # Two probe reads and a cleanup check.
        self.assertEqual(len(fake.saved), 0)

    def test_false_key_deletion_does_not_leave_fixture_behind(self):
        fake = Fake()
        skipped = False

        def missed_delete(op, name, value):
            nonlocal skipped
            if op == "delete" and len(fake.saved) == 3 and not skipped:
                skipped = True
                return 0
            return fake(op, name, value)

        with self.assertRaisesRegex(RuntimeError, "missing fixture key"):
            exercise(missed_delete)
        self.assertEqual(len(fake.saved), 0)

    def test_failed_restore_cannot_count_as_stale_detection(self):
        fake = Fake()
        with patch("erasure_native.shutil.copyfile"):
            with self.assertRaisesRegex(RuntimeError, "restored older file"):
                exercise(fake)
        self.assertEqual(len(fake.saved), 0)

    def test_lost_rotation_fails_and_cleans_all_items(self):
        fake = Fake()
        with self.assertRaises(RuntimeError):
            exercise(lambda op, *args: 0 if op == "rotate" else fake(op, *args))
        self.assertEqual(len(fake.saved), 0)

    def test_missing_entitlement_is_only_an_explicit_probe_result(self):
        def blocked(*args):
            return NO_ENTITLEMENT
        self.assertEqual(exercise(blocked, allow_missing_entitlement=True), "missing-entitlement")
        with self.assertRaises(RuntimeError):
            exercise(blocked)

    def test_timeout_after_create_removes_only_our_value(self):
        for changed in (False, True):
            fake = Fake()

            def timed_out(action, name, value):
                if action == "create":
                    fake.saved[name] = b"other" if changed else value
                    raise TimeoutExpired("create", 1)
                return fake(action, name, value)

            with self.assertRaises(TimeoutExpired):
                exercise(timed_out)
            self.assertEqual(list(fake.saved.values()), [b"other"] if changed else [])

    def test_collision_preserved(self):
        fake = Fake()
        with self.assertRaises(RuntimeError):
            exercise(lambda op, *args: DIFFERENT if op == "read" else fake(op, *args))
        self.assertEqual(len(fake.saved), 0)


if __name__ == "__main__":
    main()
