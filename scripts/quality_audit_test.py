"""Trust boundary tests for the scheduled quality audit."""

from pathlib import Path
import re
import tempfile
import unittest

import quality_audit as audit

WORKFLOW = Path(__file__).resolve().parents[1] / ".github/workflows/quality-audit.yml"
SKILL = "walking-failure-paths"
FOOTER = f"\n\n*Provenance: quality-audit ({SKILL} skill).*"


def item(number, association="OWNER", login="owner", kind="User", **extra):
    return {
        "number": number, "title": f"title {number}", "body": f"body {number}", "state": "open",
        "created_at": "2026-12-01T00:00:00Z", "updated_at": "2026-12-01T00:00:00Z", "labels": [],
        "comments": 0, "author_association": association, "user": {"login": login, "type": kind}, **extra,
    }


def create(title="area: defect", body="Context" + FOOTER):
    return {"type": "create", "title": title, "body": body}


def report(*actions):
    return {"summary": "Audited one area.", "actions": list(actions)}


class SnapshotTests(unittest.TestCase):
    def test_untrusted_text_never_reaches_the_agent(self):
        listing = [
            item(1, comments=3),
            item(2, "NONE", "stranger", title="INJECT title", body="INJECT body"),
            item(3, "CONTRIBUTOR", "fork-author", body="INJECT pr", pull_request={}),
            item(4, "CONTRIBUTOR", "github-actions[bot]", "Bot"),
            item(5, "NONE", "review-app[bot]", "Bot", body="INJECT bot"),
        ]
        comments = [
            {**item(0), "body": "trusted comment"},
            {**item(0, "NONE", "stranger"), "body": "INJECT comment"},
            {**item(0, "NONE", "review-app[bot]", "Bot"), "body": "INJECT bot comment"},
        ]
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp) / "board"
            audit.snapshot("o/r", root, lambda path: comments if "/comments" in path else listing)
            written = {p.name: p.read_text() for p in root.rglob("*") if p.is_file()}
        self.assertNotIn("INJECT", "".join(written.values()))
        self.assertIn("trusted comment", written["1.md"])
        self.assertIn("4.md", written)
        self.assertEqual({n for n in written if n.endswith(".md")}, {"1.md", "4.md"})

    def test_strangers_cannot_exhaust_the_filing_budget(self):
        fake = [item(n, "NONE", "stranger", body=FOOTER) for n in range(1, 20)]
        with tempfile.TemporaryDirectory() as temp:
            audit.snapshot("o/r", Path(temp) / "board", lambda _: [*fake, *(item(n, body=FOOTER) for n in range(30, 38))])
            self.assertEqual((Path(temp) / "board/budget.txt").read_text(), "2\n")


class PublishTests(unittest.TestCase):
    def refuse(self, action, message, skill=SKILL, items=None):
        with self.assertRaisesRegex(ValueError, message):
            audit.validate(report(action), skill, items or [item(1)])

    def test_budget_keeps_the_most_severe_findings_and_defers_the_rest(self):
        actions = [create(f"finding {n}") for n in range(4)]
        accepted, deferred = audit.validate(report(*actions), SKILL, [item(n, body=FOOTER) for n in range(1, 9)])
        self.assertEqual((accepted, deferred), (actions[:2], actions[2:]))

    def test_new_issues_need_the_exact_provenance_footer(self):
        self.refuse(create(body="Context"), "provenance")
        self.refuse(create(body="Context" + FOOTER.replace(SKILL, "grooming-the-board")), "provenance")

    def test_targets_must_be_open_and_from_trusted_authors(self):
        comment = {"type": "comment", "number": 2, "body": "evidence"}
        self.refuse(comment, "trusted author", items=[item(2, "NONE", "stranger")])
        self.refuse(comment, "trusted author", items=[item(2, state="closed")])
        self.assertEqual(audit.validate(report(comment), SKILL, [item(2)]), ([comment], []))

    def test_only_grooming_closes_and_only_issues(self):
        close = {"type": "close", "number": 1, "body": "evidence"}
        self.refuse(close, "only grooming")
        self.refuse(close, "pull requests", "grooming-the-board", [item(1, pull_request={})])
        self.assertEqual(audit.validate(report(close), "grooming-the-board", [item(1)]), ([close], []))

    def test_unknown_actions_fields_and_floods_are_refused(self):
        self.refuse({"type": "delete", "number": 1, "body": "x"}, "unknown action")
        self.refuse({**create(), "assignees": ["x"]}, "unexpected create")
        flood = [{"type": "comment", "number": 1, "body": "x"}] * (audit.MAX_COMMENT + 1)
        with self.assertRaisesRegex(ValueError, "too many comments"):
            audit.validate(report(*flood), SKILL, [item(1)])

    def test_apply_sends_text_as_data(self):
        calls = []

        def call(*args, payload=None):
            calls.append((args[-1], payload))
            return {"number": 9}

        done = audit.apply("o/r", [create("$(id)"), {"type": "close", "number": 1, "body": "why"}], call)
        self.assertEqual(done, ["Filed #9", "Closed #1"])
        self.assertEqual(
            calls,
            [
                ("repos/o/r/issues", {"title": "$(id)", "body": "Context" + FOOTER}),
                ("repos/o/r/issues/1/comments", {"body": "why"}),
                ("repos/o/r/issues/1", {"state": "closed"}),
            ],
        )

    def test_withheld_output_fails_loudly(self):
        with self.assertRaisesRegex(ValueError, "withheld"):
            audit.publish("o/r", SKILL, "", "/dev/null")


class WorkflowTests(unittest.TestCase):
    def test_agent_job_has_no_write_token_or_open_shell(self):
        source = WORKFLOW.read_text()
        agent, publisher = source.split("\n  publish:\n")
        self.assertIn("claude-code-action@", agent)
        self.assertNotIn(": write", agent)
        self.assertIn("persist-credentials: false", agent)
        self.assertEqual(
            re.findall(r'--allowedTools "([^"]+)"', agent),
            ["Read,Grep,Glob,Bash(git log:*),Bash(git show:*),Bash(git diff:*)"],
        )
        self.assertNotIn("CLAUDE_CODE_OAUTH_TOKEN", publisher)
        self.assertNotIn("claude-code-action", publisher)


if __name__ == "__main__":
    unittest.main()
