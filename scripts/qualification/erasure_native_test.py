"""Controller tests. No native store calls, even on a developer machine."""
from subprocess import TimeoutExpired
from unittest import TestCase, main
from unittest.mock import patch

from erasure_native import MISSING, DIFFERENT, NO_ENTITLEMENT, exercise, hosted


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
        self.assertEqual(exercise(fake), "rollback-undetectable")
        self.assertEqual(fake.saved, {})

    def test_lost_rotation_fails_and_cleans_both_items(self):
        fake = Fake()
        with self.assertRaises(RuntimeError):
            exercise(lambda op, *args: 0 if op == "rotate" else fake(op, *args))
        self.assertEqual(fake.saved, {})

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
        self.assertEqual(fake.saved, {})


if __name__ == "__main__":
    main()
