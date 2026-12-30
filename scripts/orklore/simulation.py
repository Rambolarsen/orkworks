"""Offline OrkLore exercise. Only the invented scenario below runs as a script."""

import json
from copy import deepcopy
from dataclasses import dataclass
from typing import Callable, Optional

from calculator import DAY, FREEZE, WINDOW, Task, calculate
from consent import Consent, Grant
from evidence import Admission, Evidence, Reservation, Result, Submission, adapt
from stream import Delivery, Stream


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

        evidence = fixture.read()
        if not still_authorized():
            return
        inputs = adapt(evidence, grant, pair.adoption)
        if inputs is None or not still_authorized():
            return
        report = calculate(grant.start, pair.adoption, now, *inputs)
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


def invented_pair(grant):
    """Invent producer records and a separate, complete set of deliveries."""
    admissions, submissions, reservations, results = [], [], [], []

    def run(name, outcome, at):
        reservations.append(Reservation(grant, at, len(submissions), name))
        results.append(Result(grant, at + 1, len(reservations), outcome))

    for day, counts in [(1, (24, 10, 6, 1, 1)), (36, (30, 6, 4, 2, 2))]:
        outcomes = ("pass", "retry", "partial", "interrupted", "missing")
        for outcome, count in zip(outcomes, counts):
            for _ in range(count):
                key = str(len(admissions))
                start = grant.start + day * DAY + len(admissions) * 6
                task = Task(key, start, start + 5, None, "fix", "demo", "v1", ("unit", "lint"))
                admissions.append(Admission(grant, start, task))
                if outcome == "missing":
                    continue
                submissions.append(Submission(grant, start + 1, key, "rev"))
                unit = "fail" if outcome in ("retry", "partial") else "pass"
                run("unit", unit, start + 2)
                if outcome != "partial":
                    run("lint", "interrupted" if outcome == "interrupted" else "pass", start + 2)
                if outcome == "retry":
                    run("unit", "pass", start + 4)

    def delivered(facts):
        copies = tuple(Delivery(i, fact, fact.at) for i, fact in enumerate(facts, 1))
        return Stream(tuple(facts), copies)

    return Evidence(delivered(admissions), delivered(submissions), delivered(reservations),
                    delivered(results), clear_at_adoption=True)


def example_timeline(grant):
    return Timeline(grant, lambda: invented_pair(grant))


def example():
    study = Study()
    grant = study.enroll_example("fictional-repository")
    study.adopt(grant, 35 * DAY)
    study.finish(grant, 70 * DAY, example_timeline(grant))
    return study.preview(grant, 70 * DAY)


def describe(report):
    lines = ["Synthetic preview"]
    rates = {}
    bounds = {}
    for label in ("before", "after"):
        counts = report[label]
        known, eligible = counts["known"], counts["eligible"]
        passed = counts["passed_first"]
        unknown = eligible - known
        rates[label] = passed / known
        low, high = passed / eligible, (passed + unknown) / eligible
        bounds[label] = low, high
        lines.append(
            f"{label.capitalize()}  {passed}/{known} passed first time ({rates[label]:.1%}), "
            f"coverage {known}/{eligible} ({known/eligible:.1%}), {unknown} unknown"
        )
        lines.append(f"  First-pass rate if all unknowns failed or passed  {low:.1%} to {high:.1%}")

    # Worst case for improvement gives every missing baseline task a pass
    # and every missing follow-up task a failure. Reverse for the best case.
    change = rates["after"] - rates["before"]
    low = bounds["after"][0] - bounds["before"][1]
    high = bounds["after"][1] - bounds["before"][0]
    lines.append(f"Change among known outcomes  {100 * change:+.1f} percentage points")
    lines.append(f"Possible change across all starts  {100 * low:+.1f} to {100 * high:+.1f} percentage points")
    if low < 0 < high and change != 0:
        lines.append("Missing outcomes could reverse the observed direction.")
    lines.append("Task selection and difficulty may differ. This comparison cannot establish causation.")
    return "\n".join(lines)


if __name__ == "__main__":
    preview = example()
    print(describe(preview))
    print(json.dumps(preview, indent=2))
