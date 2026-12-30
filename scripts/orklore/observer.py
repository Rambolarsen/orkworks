"""Compare invented, minimized Taskmaster reports. No live packet input."""

from dataclasses import dataclass
import sys
from typing import Optional


@dataclass(frozen=True)
class Report:
    """One synthetic revision after attribution and evidence validation."""

    revision: int
    snapshot: int
    result: Optional[str] = None
    review: Optional[str] = None  # Only independent reviews are represented.
    usable: bool = True

    def __post_init__(self):
        if any(type(n) is not int or n < 1 for n in (self.revision, self.snapshot)):
            raise ValueError("Expected positive synthetic labels")
        if (type(self.usable) is not bool
                or self.result not in (None, "passed", "failed", "not_run")
                or self.review not in (None, "findings", "no_findings")):
            raise ValueError("Unknown evidence")


def summarize(group):
    """One ordered history per recommendation. Empty histories count too."""
    counts = dict(total=0, known=0, passed=0, not_run=0, missing=0,
                  reviewed=0, findings=0, cleared=0)
    for history in group:
        counts["total"] += 1
        latest = None
        finding = None
        reviewed = cleared = False
        for report in history:
            if report == latest:
                continue
            if latest is not None and report.revision <= latest.revision:
                raise ValueError("Conflicting or out-of-order report")
            latest = report
            if not report.usable or report.review is None:
                continue
            reviewed = True
            if report.review == "findings":
                finding = report.snapshot
                cleared = False
            elif finding is not None and report.snapshot != finding:
                cleared = True

        if latest is None or not latest.usable:
            counts["missing"] += 1
            continue
        if latest.result in ("passed", "failed"):
            counts["known"] += 1
            counts["passed"] += latest.result == "passed"
        elif latest.result == "not_run":
            counts["not_run"] += 1
        else:
            counts["missing"] += 1
        counts["reviewed"] += reviewed
        counts["findings"] += finding is not None
        counts["cleared"] += cleared
    return counts


def compare(before, after):
    groups = (summarize(before), summarize(after))

    def rate(count, total):
        percent = f"{count / total:.1%}" if total else "n/a"
        return f"{count}/{total} ({percent})"

    lines = [f"{'Synthetic workflow reports':36} {'Before':>16} {'After':>16}"]
    for label, numerator, denominator in (
        ("Reported passes", "passed", "known"),
        ("Verification coverage", "known", "total"),
        ("Reported as not run", "not_run", "total"),
        ("Missing verification", "missing", "total"),
        ("Review coverage", "reviewed", "total"),
        ("Reviews with findings", "findings", "reviewed"),
        ("Later clean review after findings", "cleared", "findings"),
    ):
        left, right = (rate(g[numerator], g[denominator]) for g in groups)
        lines.append(f"{label:36} {left:>16} {right:>16}")
    lines.append("Each recommendation counts once. Coverage and task mix may differ.")
    lines.append("Reports cannot establish first attempts, completed fixes or causation.")
    return "\n".join(lines)


def main(args):
    if args != ["--synthetic"]:
        sys.exit("Usage: python3 -B -S scripts/orklore/observer.py --synthetic")

    clean = Report(1, 1, "passed", "no_findings")
    findings = Report(1, 1, "passed", "findings")
    follow_up = Report(2, 2, "passed", "no_findings")
    failed = Report(1, 1, "failed")
    skipped = Report(1, 1, "not_run")
    before = ((clean,), (findings,), (findings, follow_up), (failed,), (failed,), ())
    after = ((clean,), (clean,), (findings, follow_up), (skipped,), (), ())
    print(compare(before, after))


if __name__ == "__main__":
    main(sys.argv[1:])
