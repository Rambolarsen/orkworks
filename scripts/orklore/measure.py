"""Execute the fixed synthetic verification exercise. No repository inputs."""

import sys
from pathlib import Path
from tempfile import TemporaryDirectory

from calculator import DAY, FREEZE
from fixture_store import Store
from qualification import Pilot
from simulation import describe


# Each tuple is one task's submissions, in order. An empty tuple is a start
# without a submission. Case names select code, never the measured outcome.
_BEFORE = (("pass",),) * 12 + (("fail", "pass"),) * 7 + (
    ("forged",), ("snapshot_failed", "pass"), (),
)
_AFTER = (("pass",),) * 15 + (("fail", "pass"),) * 4 + (
    ("forged",), ("snapshot_failed", "pass"), (), ("setup",), ("empty",),
)


def measure(*, track=False):
    """Run one disposable comparison, returning only its six counts and study."""
    with TemporaryDirectory() as directory:
        checkout = object()
        session = object()
        pilot = Pilot(Store(Path(directory)), checkout)
        pilot.join()  # Simulated personal declaration and confirmation.
        try:
            for opening, tasks in ((0, _BEFORE), (FREEZE, _AFTER)):
                if opening:
                    pilot.adopt(opening)
                for day, submissions in enumerate(tasks, 1):
                    handle = pilot.start(checkout, (opening, day), opening + day * DAY, session=session)
                    if handle is None:
                        return None
                    for attempt, case in enumerate(submissions):
                        if track and attempt:
                            resumed = pilot.transfer(checkout, handle, session)
                            session = object()
                            handle = pilot.transfer(checkout, resumed, session)
                            if handle is None:
                                return None
                        if pilot.submit(handle, case) is None:
                            return None
                    # Empty sequences abandon the admitted task without a submission.
                    if not pilot.end(handle):
                        return None
            return pilot.finish(2 * FREEZE)
        finally:
            pilot.decline()


if __name__ == "__main__":
    if len(sys.argv) != 1:
        sys.exit("This exercise takes no arguments.")
    report = measure()
    if report is None:
        sys.exit("Comparison unavailable. Check runner evidence and sample size.")
    print(describe(report))
