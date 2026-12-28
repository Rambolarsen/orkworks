"""Join four invented producer records. No live source or storage."""

from dataclasses import dataclass, replace
from typing import Optional

from calculator import FREEZE, WINDOW, Check, Task
from consent import Grant
from stream import Stream


@dataclass(frozen=True)
class Admission:
    grant: Grant
    at: int
    task: Task  # One logical start, with its eventual end or active state.


@dataclass(frozen=True)
class Submission:
    grant: Grant
    at: int
    task: str
    revision: Optional[str]  # Accepted, but snapshot preparation may have failed.


@dataclass(frozen=True)
class Reservation:
    grant: Grant
    at: int
    submission: int  # One-based position in the producer's submissions.
    name: str


@dataclass(frozen=True)
class Result:
    grant: Grant
    at: int
    reservation: int
    result: str


@dataclass(frozen=True)
class Evidence:
    admissions: Stream
    submissions: Stream
    reservations: Stream
    results: Stream
    clear_at_adoption: bool


def _valid(fact, kind, grant):
    if type(fact) is not kind or fact.grant is not grant or type(fact.at) is not int:
        return False
    if kind is Reservation:
        return type(fact.submission) is int
    if kind is Result:
        return type(fact.reservation) is int
    return True


def _verified(stream, kind, grant, adoption):
    if stream.expected is None:
        return None
    previous = grant.start
    for fact in stream.expected:
        if not _valid(fact, kind, grant) or fact.at < previous:
            return None
        previous = fact.at
    if any(not _valid(d.fact, kind, grant) for d in stream.deliveries):
        return None
    # A later delivery cannot repair a gap at the earlier freeze.
    if stream.reconcile(grant.start + FREEZE) is None:
        return None
    return stream.reconcile(adoption + FREEZE)


def adapt(evidence: Evidence, grant: Grant, adoption: int):
    """Return scoped calculator inputs, or None if continuity is unproven."""
    if evidence.clear_at_adoption is not True:
        return None

    admissions = _verified(evidence.admissions, Admission, grant, adoption)
    submissions = _verified(evidence.submissions, Submission, grant, adoption)
    reservations = _verified(evidence.reservations, Reservation, grant, adoption)
    results = _verified(evidence.results, Result, grant, adoption)
    if any(rows is None for rows in (admissions, submissions, reservations, results)):
        return None

    tasks = {}
    received = {}
    for row in admissions:
        task = row.fact.task
        if (task.start != row.fact.at or task.revision is not None
                or tasks.setdefault(task.key, task) != task):
            return None
        received.setdefault(task.key, row.received)

    # Pin the first submission even if it never launched a check.
    first = {}
    candidates = {}
    for row in submissions:
        candidate = row.fact
        task = tasks.get(candidate.task)
        if task is None or candidate.at < task.start:
            return None
        if candidate.revision is not None and not candidate.revision:
            return None
        if task.end is not None and candidate.at > task.end:
            return None
        candidates[row.sequence] = row
        freeze = (grant.start if task.start < grant.start + WINDOW else adoption) + FREEZE
        if task.key not in first and row.received < freeze:
            first[task.key] = row.sequence
            tasks[task.key] = replace(task, revision=candidate.revision)

    attempts = {}
    pinned = {}
    for row in reservations:
        reservation = row.fact
        submission = candidates.get(reservation.submission)
        if (submission is None or submission.fact.revision is None
                or reservation.at < submission.fact.at):
            return None
        key = submission.fact.task
        task = tasks[key]
        if not reservation.name or (task.end is not None and reservation.at > task.end):
            return None
        attempts[row.sequence] = row
        if first.get(key) == reservation.submission and reservation.name in task.suite:
            pinned.setdefault((key, reservation.name), row.sequence)

    checks = []
    for row in results:
        result = row.fact
        attempt = attempts.get(result.reservation)
        if (attempt is None or result.at < attempt.fact.at
                or result.result not in ("pass", "fail", "interrupted", "skipped")):
            return None
        submission = candidates[attempt.fact.submission]
        key, name = submission.fact.task, attempt.fact.name
        if pinned.get((key, name)) == result.reservation:
            linked = max(received[key], submission.received, attempt.received, row.received)
            checks.append(Check(key, submission.fact.revision, name, 1, result.result, linked))
    return list(tasks.values()), checks
