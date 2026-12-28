"""Offline OrkLore exercise. Only the invented scenario below runs as a script."""

import json
from copy import deepcopy
from dataclasses import dataclass
from typing import Callable, Optional

from calculator import DAY, FREEZE, WINDOW, Check, Task, calculate
from consent import Consent, Grant


@dataclass(frozen=True)
class Timeline:
    grant: Grant
    read: Callable
    coverage: bool = True
    comparable: bool = True


@dataclass
class Pair:
    adoption: int
    finished: bool = False
    report: Optional[dict] = None
    expires: Optional[int] = None


class Study:
    """Single-threaded, simulated hours. No durable grants or background work."""

    def __init__(self):
        self._pairs = {}
        self.consent = Consent(lambda repo: self._pairs.pop(repo, None))

    def enroll_example(self, repo):
        """Simulate an explicit confirmation using a fictional identity."""
        self.consent.declare(repo, personal=True, binding="fictional-" + repo)
        review = self.consent.review((repo,))
        self.consent.confirm(review, self.consent.now)
        return self.consent.grant(repo)

    def _current(self, grant, now):
        return (self.consent.advance(now) and grant is not None
                and self.consent.grant(grant.repo) is grant)

    def adopt(self, grant, now, *, earlier_change=False):
        if not self._current(grant, now):
            return
        if earlier_change or now < grant.start + WINDOW:
            self._pairs[grant.repo] = Pair(now, finished=True)
            return
        self._pairs.setdefault(grant.repo, Pair(now))

    def finish(self, grant, now, fixture):
        """Evaluate an immutable synthetic timeline once, after both freezes."""
        if not self._current(grant, now):
            return
        pair = self._pairs.get(grant.repo)
        if pair is None or pair.finished or now < pair.adoption + FREEZE:
            return
        if fixture.grant is not grant:
            return
        pair.finished = True
        if fixture.coverage is not True or fixture.comparable is not True:
            return

        def still_authorized():
            return (self.consent.grant(grant.repo) is grant
                    and self._pairs.get(grant.repo) is pair)

        tasks, checks = fixture.read()
        if not still_authorized():
            return
        report = calculate(grant.start, pair.adoption, now, tasks, checks)
        if still_authorized() and report is not None:
            pair.report = report
            pair.expires = self.consent.now + DAY

    def preview(self, grant, now):
        if not self._current(grant, now):
            return None
        pair = self._pairs.get(grant.repo)
        if pair is None or pair.expires is None:
            return None
        if now >= pair.expires:
            pair.report = None
        return deepcopy(pair.report)


def invented_pair():
    """Build the worked example in specs/orklore-local.md without any inputs."""
    tasks, checks = [], []
    for day, counts in [(1, (24, 10, 6, 1, 1)), (36, (30, 6, 4, 2, 2))]:
        start = day * DAY
        for outcome, count in zip(("pass", "retry", "partial", "interrupted", "missing"), counts):
            for _ in range(count):
                key = str(len(tasks))
                tasks.append(Task(key, start, start + 4, "rev", "fix", "demo", "v1",
                                  ("unit", "lint")))
                if outcome == "missing":
                    continue
                unit = "fail" if outcome in ("retry", "partial") else "pass"
                checks.append(Check(key, "rev", "unit", 1, unit, start + 1))
                if outcome != "partial":
                    lint = "interrupted" if outcome == "interrupted" else "pass"
                    checks.append(Check(key, "rev", "lint", 1, lint, start + 2))
                if outcome == "retry":
                    checks.append(Check(key, "rev", "unit", 2, "pass", start + 3))
    return tasks, checks


def example():
    study = Study()
    grant = study.enroll_example("fictional-repository")
    study.adopt(grant, 35 * DAY)
    study.finish(grant, 70 * DAY, Timeline(grant, invented_pair))
    return study.preview(grant, 70 * DAY)


def describe(report):
    lines = ["Synthetic preview"]
    for label in ("before", "after"):
        counts = report[label]
        known, eligible = counts["known"], counts["eligible"]
        rate = counts["passed_first"] / known
        lines.append(f"{label}: {rate:.1%} first pass, coverage {known}/{eligible} ({known/eligible:.1%})")
    return "\n".join(lines)


if __name__ == "__main__":
    preview = example()
    print(describe(preview))
    print(json.dumps(preview, indent=2))
