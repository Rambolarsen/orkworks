"""Run the fixed desktop Taskmaster examples through the local observer."""

import json
from pathlib import Path
import subprocess
import sys

from observer import Report, compare


def groups():
    fixtures = Path(__file__).resolve().parents[2] / "apps/desktop/tests/fixtures"
    source = 'import { examples } from "./orklorePackets.ts"; process.stdout.write(JSON.stringify(examples()))'
    run = subprocess.run(
        ["node", "--experimental-strip-types", "--input-type=module", "-e", source],
        cwd=fixtures, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
        check=True, timeout=15,
    )
    data = json.loads(run.stdout)
    return tuple([[Report(**row) for row in history] for history in data[key]]
                 for key in ("before", "after"))


def main(args):
    if args != ["--synthetic"]:
        sys.exit("Usage: python3 -B -S scripts/orklore/taskmaster_demo.py --synthetic")
    print(compare(*groups()))


if __name__ == "__main__":
    main(sys.argv[1:])
