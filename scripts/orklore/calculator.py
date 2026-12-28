"""Paired first-attempt counts from one synthetic, consent-scoped timeline."""

from collections import defaultdict
from dataclasses import dataclass
from typing import Optional

DAY = 24
WINDOW = 28 * DAY
FREEZE = WINDOW + 7 * DAY


@dataclass(frozen=True)
class Task:
    key: str
    start: int
    end: Optional[int]
    revision: Optional[str]  # None means no submission.
    category: str
    harness: str
    model: str
    suite: tuple[str, ...]


@dataclass(frozen=True)
class Check:
    task: str
    revision: str
    name: str
    attempt: int
    result: str
    received: int


def _outcome(task, observations, freeze):
    if task.revision is None:
        return None
    first = {}
    for check in observations:
        if (check.revision != task.revision or check.name not in task.suite
                or check.attempt != 1 or not task.start <= check.received < freeze):
            continue
        if first.setdefault(check.name, check.result) != check.result:
            return None
    if "fail" in first.values():
        return False
    if all(first.get(name) == "pass" for name in task.suite):
        return True
    return None


def calculate(start, adoption, now, tasks, checks, *, coverage=True, comparable=True):
    """Return only the minimum report. None means a comparison is unavailable."""
    if coverage is not True or comparable is not True:
        return None
    if any(type(t) is not int or t < 0 for t in (start, adoption, now)):
        return None
    if adoption < start + WINDOW or now < adoption + FREEZE:
        return None

    windows = {"before": start, "after": adoption}
    by_key = {}
    conditions = None
    for task in tasks:
        if type(task.start) is not int:
            return None
        if task.start >= adoption + WINDOW:
            continue
        if task.end is not None and (type(task.end) is not int or not task.start <= task.end <= now):
            return None
        if task.start < adoption and (task.end is None or task.end > adoption):
            return None
        if task.start < start or start + WINDOW <= task.start < adoption:
            continue
        if task.revision is not None and not task.revision:
            return None
        if not task.key or by_key.setdefault(task.key, task) != task:
            return None
        profile = (task.category, task.harness, task.model, task.suite)
        if not all(profile) or not all(task.suite) or len(set(task.suite)) != len(task.suite):
            return None
        if conditions is not None and profile != conditions:
            return None
        conditions = profile

    observations = defaultdict(list)
    for check in checks:
        if check.task in by_key:
            observations[check.task].append(check)

    report = {"study": "instruction-scoping-v1"}
    for label, opening in windows.items():
        results = [_outcome(task, observations[task.key], opening + FREEZE)
                   for task in by_key.values() if opening <= task.start < opening + WINDOW]
        known = len(results) - results.count(None)
        if known < 20:
            return None
        report[label] = {"eligible": len(results), "known": known,
                         "passed_first": results.count(True)}
    return report
