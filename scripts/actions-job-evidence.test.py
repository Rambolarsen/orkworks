import importlib.util
import io
from contextlib import redirect_stderr, redirect_stdout
import unittest
from pathlib import Path
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("actions-job-evidence.py")
SPEC = importlib.util.spec_from_file_location("actions_job_evidence", SCRIPT)
module = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(module)

REPO = "owner/repo"
JOB = {"id": 123, "run_id": 456, "run_attempt": 2, "head_sha": "abc",
       "check_run_url": "https://api.github.com/repos/owner/repo/check-runs/789",
       "name": "build", "status": "completed", "conclusion": "failure",
       "steps": [{"name": "test", "conclusion": "failure"}]}
CHECK = {"id": 789, "head_sha": "abc", "status": "completed",
         "conclusion": "failure", "output": {"summary": "test failed", "annotations_count": 2}}


class EvidenceTests(unittest.TestCase):
    def test_exact_job_and_all_annotation_pages(self):
        first = {"message": "first", "annotation_level": "failure"}
        second = {"message": "second", "annotation_level": "warning"}
        with patch.object(module, "api", side_effect=[JOB, CHECK, [[first], [second]]]) as api:
            evidence = module.collect(REPO, 123)
        self.assertEqual(evidence["job"], JOB)
        self.assertEqual(evidence["checkRun"], CHECK)
        self.assertEqual(evidence["annotations"], [first, second])
        self.assertEqual(evidence["logs"], "not-requested")
        self.assertEqual([call.args for call in api.call_args_list], [
            ("repos/owner/repo/actions/jobs/123",),
            ("repos/owner/repo/check-runs/789",),
            ("repos/owner/repo/check-runs/789/annotations", "--paginate", "--slurp"),
        ])

    def test_empty_annotations_are_not_log_evidence(self):
        with patch.object(module, "api", side_effect=[JOB, CHECK, [[]]]):
            evidence = module.collect(REPO, 123)
        self.assertEqual(evidence["annotations"], [])
        self.assertEqual(evidence["logs"], "not-requested")

    def test_api_failure_does_not_return_an_empty_report(self):
        with patch.object(module, "api", side_effect=[JOB, CHECK, RuntimeError("denied")]):
            with self.assertRaisesRegex(RuntimeError, "denied"):
                module.collect(REPO, 123)

    def test_cli_api_failure_is_nonzero_without_partial_json(self):
        stdout, stderr = io.StringIO(), io.StringIO()
        error = module.subprocess.CalledProcessError(1, ["gh", "api"])
        with patch.object(module.sys, "argv", [str(SCRIPT), REPO, "123"]), \
                patch.object(module, "api", side_effect=[JOB, CHECK, error]), \
                redirect_stdout(stdout), redirect_stderr(stderr):
            self.assertEqual(module.main(), 1)
        self.assertEqual(stdout.getvalue(), "")
        self.assertIn("could not collect complete API evidence", stderr.getvalue())

    def test_invalid_scope_never_calls_api(self):
        with patch.object(module, "api") as api:
            for repo, job_id in [("owner/..", 123), ("owner/repo", 0), ("https://github.com/owner/repo", 123)]:
                with self.subTest(repo=repo, job_id=job_id), self.assertRaises(ValueError):
                    module.collect(repo, job_id)
            api.assert_not_called()

    def test_rejects_mismatched_check_head_and_foreign_check_url(self):
        for job, check in [(JOB, {**CHECK, "head_sha": "wrong"}),
                           ({**JOB, "check_run_url": "https://api.github.com/repos/other/repo/check-runs/789"}, CHECK)]:
            with self.subTest(job=job, check=check):
                with patch.object(module, "api", side_effect=[job, check]) as api:
                    with self.assertRaises(ValueError):
                        module.collect(REPO, 123)
                    self.assertLessEqual(api.call_count, 2)

    def test_api_uses_read_only_github_host_and_pagination(self):
        with patch.object(module.subprocess, "check_output", return_value="[[]]") as run:
            self.assertEqual(module.api("repos/owner/repo/check-runs/789/annotations", "--paginate", "--slurp"), [[]])
        run.assert_called_once_with(["gh", "api", "--hostname", "github.com", "--method", "GET",
                                     "repos/owner/repo/check-runs/789/annotations", "--paginate", "--slurp"], text=True)


if __name__ == "__main__":
    unittest.main()
