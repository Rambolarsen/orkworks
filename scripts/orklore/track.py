"""Development-only task ownership exercise with no workspace input."""

import sys

from measure import measure
from simulation import describe


def main(args):
    if args != ["--synthetic"]:
        sys.exit("Usage: python3 -B -S scripts/orklore/track.py --synthetic")
    report = measure(track=True)
    if report is None:
        sys.exit("Synthetic comparison unavailable.")
    print("Synthetic tasks with resumes and session handoffs")
    print(describe(report))


if __name__ == "__main__":
    main(sys.argv[1:])
