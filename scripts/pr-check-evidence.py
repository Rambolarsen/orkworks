#!/usr/bin/env python3
"""Read a head-bound snapshot of reported PR checks; not a merge decision."""
import argparse
import json
import re
import subprocess
import sys

BUCKETS = ("pass", "fail", "pending", "skipping", "cancel")


def pr_metadata(repo, pr):
    return json.loads(subprocess.check_output(
        ["gh", "api", "--hostname", "github.com", "--method", "GET", f"repos/{repo}/pulls/{pr}"],
        text=True, timeout=30,
    ))


def checks(repo, pr, *, required):
    command = ["gh", "pr", "checks", str(pr), "--repo", f"github.com/{repo}",
               "--json", "name,bucket,state,workflow,link"]
    if required:
        command.append("--required")
    try:
        result = subprocess.run(command, capture_output=True, text=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"state": "unavailable", "queryExit": None, "error": type(error).__name__,
                "checks": []}
    base = {"queryExit": result.returncode, "checks": []}
    no_checks = result.stderr.strip().startswith("no checks reported on ") or (
        required and result.stderr.strip().startswith("no required checks reported on ")
    )
    if result.returncode == 1 and not result.stdout.strip() and no_checks:
        return {**base, "state": "unreported"}
    try:
        rows = json.loads(result.stdout)
    except ValueError:
        rows = None
    if (result.returncode not in (0, 1, 8) or not isinstance(rows, list)
            or any(not isinstance(row, dict) or not all(isinstance(row.get(key), str)
                   for key in ("name", "bucket", "state")) for row in rows)):
        return {**base, "state": "unavailable",
                "error": result.stderr.strip()[:600] or "check inventory unavailable or malformed"}
    if not rows:
        return {**base, "state": "unreported"}
    counts = {bucket: 0 for bucket in (*BUCKETS, "unknown")}
    for row in rows:
        bucket = row["bucket"]
        counts[bucket if bucket in BUCKETS else "unknown"] += 1
    failures = counts["fail"] + counts["cancel"]
    inconsistent_exit = (result.returncode == 8 and not counts["pending"]) or (
        result.returncode == 1 and not failures
    )
    if counts["unknown"] or inconsistent_exit:
        state = "unknown"
    elif counts["pending"]:
        state = "pending-with-failures" if failures else "pending"
    elif failures:
        state = "failed-or-cancelled"
    else:
        state = "reported-terminal"
    return {**base, "state": state, "counts": counts, "checks": rows}


def identity(pr):
    return pr["number"], pr["head"]["sha"], pr["base"]["ref"]


def collect(repo, pr):
    if not re.fullmatch(r"[A-Za-z0-9-]+/[A-Za-z0-9_.-]+", repo) or repo.split("/")[1] in (".", ".."):
        raise ValueError("expected a GitHub.com OWNER/REPO")
    if pr <= 0:
        raise ValueError("expected a positive pull request number")
    before = pr_metadata(repo, pr)
    number, sha, base_ref = identity(before)
    if number != pr or not sha or not base_ref:
        raise ValueError("missing or mismatched PR identity")
    required = checks(repo, pr, required=True)
    all_checks = checks(repo, pr, required=False)
    after = pr_metadata(repo, pr)
    if identity(after) != (number, sha, base_ref):
        raise ValueError("PR head or base changed during collection; discard and repeat the snapshot")
    gaps = {"unknown", "unreported", "unavailable"}
    return {
        "repository": repo,
        "pr": {"number": number, "headSha": sha, "baseRef": base_ref,
               "state": after.get("state"), "draft": after.get("draft"),
               "mergeable": after.get("mergeable"), "mergeableState": after.get("mergeable_state")},
        "required": required,
        "all": all_checks,
        # Both queries returned recognizable rows; this is not proof that all
        # configured required contexts were reported or that merging is allowed.
        "bothQueriesReported": required["state"] not in gaps and all_checks["state"] not in gaps,
    }


def print_summary(snapshot):
    pr = snapshot["pr"]
    print(f"{snapshot['repository']}#{pr['number']} @ {pr['headSha']}")
    for key in ("required", "all"):
        inventory = snapshot[key]
        counts = inventory.get("counts", {})
        totals = " ".join(f"{bucket}={count}" for bucket, count in counts.items())
        print(f"{key.title()}: {inventory['state']}  {totals or 'counts unavailable'}")
        for row in inventory["checks"]:
            if row["bucket"] in ("pending", "fail", "cancel"):
                print(f"  {row['bucket']}: {json.dumps(row['name'])}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository", metavar="OWNER/REPO")
    parser.add_argument("pull_request", type=int)
    parser.add_argument("--summary", action="store_true",
                        help="show required and all check results as text instead of JSON")
    args = parser.parse_args()
    try:
        snapshot = collect(args.repository, args.pull_request)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError, TypeError) as error:
        print(f"pr-check-evidence: snapshot could not be confirmed: {error}", file=sys.stderr)
        return 1
    if args.summary:
        print_summary(snapshot)
    else:
        print(json.dumps(snapshot, indent=2))
    return 0 if snapshot["bothQueriesReported"] else 2


if __name__ == "__main__":
    sys.exit(main())
