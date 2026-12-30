"""Disposable, single-checkout qualification driver. Only for synthetic tests."""

import sqlite3
from dataclasses import dataclass, replace

from calculator import DAY, FREEZE, WINDOW, Task
from evidence import Admission, Evidence, Reservation, Result, Submission
from fixture_runner import run_fixture
from simulation import Study, Timeline
from stream import Delivery, Stream


def _delivered(facts):
    return Stream(tuple(facts), tuple(Delivery(i, f, f.at) for i, f in enumerate(facts, 1)))


@dataclass(frozen=True, eq=False)
class TaskHandle:
    """Only the exact current instance can act on an admitted task."""

    key: str
    session: object


class Pilot:
    """One simulated enrollment. Only an aggregate count touches fixture storage."""

    def __init__(self, store, checkout):
        self.store = store
        self.checkout = checkout
        self.study = Study()
        self.ticket = self.grant = self.adoption = None
        self.sealed = False
        self._clear()

    def _clear(self):
        self.admissions = []
        self.submissions = []
        self.reservations = []
        self.results = []
        self.requests = {}
        self.active = None

    def join(self):
        if self.ticket is not None:
            raise ValueError("Use a new pilot for a new enrollment")
        self.ticket = self.store.enroll()
        self.grant = self.study.enroll_example("invented")

    def decline(self):
        if self._allowed():
            self._close()
        else:
            self.study.consent.decline()

    def _allowed(self):
        if self.ticket is None:
            return False
        if (self.store.allowed(self.ticket)
                and self.study.consent.grant("invented") is self.grant):
            return True
        self.study.consent.withdraw()
        self._clear()
        return False

    def _close(self):
        self.study.consent.withdraw()
        self._clear()
        self.store.withdraw()

    def start(self, checkout, request, now, *, session):
        if session is None or checkout is not self.checkout or self.sealed or not self._allowed():
            return None
        deadline = FREEZE if self.adoption is None else self.adoption + FREEZE
        if not self.study.consent.advance(now) or now > deadline:
            self._close()
            return None
        if request in self.requests:
            original = self.requests[request]
            if original is self.active and original.session is session:
                return original
            return None
        if self.active is not None:
            return None
        if now >= (self.adoption or 0) + WINDOW:
            return None
        key = str(len(self.admissions))
        task = Task(key, now, None, None, "fix", "fixture", "v1", ("unit",))
        self.admissions.append(Admission(self.grant, now, task))
        self.requests[request] = self.active = TaskHandle(key, session)
        return self.active

    def _owns(self, handle):
        return self._allowed() and not self.sealed and handle is not None and handle is self.active

    def transfer(self, checkout, handle, session):
        """Rotate ownership on same-session resume or explicit session handoff."""
        if not self._owns(handle) or checkout is not self.checkout or session is None:
            return None
        self.active = TaskHandle(handle.key, session)
        return self.active

    def end(self, handle):
        """Finish or abandon. Both retain the start and any accepted evidence."""
        if not self._owns(handle):
            return False
        last = self.admissions[-1]
        self.admissions[-1] = replace(last, task=replace(last.task, end=self.study.consent.now))
        self.active = None
        return True

    def adopt(self, now):
        if not self._allowed() or self.sealed or self.adoption is not None:
            return
        if (self.active is not None or not self.study.consent.advance(now)
                or not WINDOW <= now <= FREEZE):
            self._close()
            return
        self.study.adopt(self.grant, now)
        self.adoption = now

    def submit(self, handle, case):
        """Explicit fixture submission. The observer never starts checks on enrollment."""
        if not self._owns(handle):
            return None
        now = self.study.consent.now
        accepted = Submission(self.grant, now, handle.key, None)
        self.submissions.append(accepted)
        position = len(self.submissions)
        reservation = None

        def reserve():
            nonlocal reservation
            if not self._owns(handle) or reservation is not None:
                return False
            self.submissions[position - 1] = replace(accepted, revision=f"snapshot-{position}")
            self.reservations.append(Reservation(self.grant, self.study.consent.now, position, "unit"))
            reservation = len(self.reservations)
            return True

        outcome = run_fixture(case, before_dispatch=reserve)
        if self._allowed() and not self.sealed and reservation is not None:
            self.results.append(Result(self.grant, self.study.consent.now, reservation, outcome))
        return outcome

    def finish(self, now):
        if not self._allowed() or self.sealed:
            return None
        if self.adoption is None or now > 2 * FREEZE:
            self._close()
            return None
        if now < self.adoption + FREEZE:
            return None
        self.sealed = True

        def evidence():
            return Evidence(_delivered(self.admissions), _delivered(self.submissions),
                            _delivered(self.reservations), _delivered(self.results),
                            clear_at_adoption=True)

        self.study.finish(self.grant, now, Timeline(self.grant, evidence))
        self._clear()
        report = self.study.preview(self.grant, now)
        try:
            saved = report is not None and self.store.save(self.ticket, report["after"]["known"])
        except sqlite3.Error:
            self._close()
            raise
        if not saved:
            self._close()
            return None
        return self.preview(now)

    def preview(self, now):
        if not self._allowed() or not self.sealed:
            return None
        report = self.study.preview(self.grant, now)
        if report is None or now >= 2 * FREEZE + DAY:
            self._close()
            return None
        return report
