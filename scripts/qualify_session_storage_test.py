import unittest
from unittest.mock import patch

import qualify_session_storage as suite


class GroupTests(unittest.TestCase):
    def test_partition_is_checked_per_target_even_with_shared_names(self):
        # A global comparison would miss a shared test moving between targets.
        with patch.object(suite, "targets", return_value=["first", "second"]), \
                patch.object(suite, "listed", side_effect=[
                    ["shared"], ["shared"], [], ["shared"], [], ["shared"]]):
            suite.inventory()
        for runtime, remaining in [([], []), (["shared"], ["shared"]),
                                   (["shared", "shared"], []), (["other"], [])]:
            with self.subTest(runtime=runtime, remaining=remaining), \
                    patch.object(suite, "targets", return_value=["first", "second"]), \
                    patch.object(suite, "listed", side_effect=[
                        ["shared"], runtime, remaining, ["shared"], [], ["shared"]]):
                with self.assertRaisesRegex(ValueError, "first"):
                    suite.inventory()

    def test_no_targets_or_no_tests_cannot_qualify(self):
        for targets in [[], ["empty"]]:
            with patch.object(suite, "targets", return_value=targets), \
                    patch.object(suite, "listed", return_value=[]):
                with self.assertRaises(ValueError):
                    suite.inventory()

    def test_run_preserves_locked_feature_suite_and_thread_limit(self):
        for group in ("runtime", "remaining"):
            with patch.object(suite.subprocess, "run") as run:
                suite.run_group(group)
            args = run.call_args.args[0]
            self.assertEqual(args[:5], ["cargo", "test", "--locked", "--features", "sqlite-activation"])
            self.assertIn("--no-fail-fast", args)
            self.assertEqual(args[args.index("--") + 1:], ["--test-threads=2", *suite.GROUPS[group]])
            self.assertTrue(run.call_args.kwargs["check"])


if __name__ == "__main__":
    unittest.main()
