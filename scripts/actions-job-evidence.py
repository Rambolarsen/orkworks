#!/usr/bin/env python3
"""Collect check evidence for an exact GitHub Actions job, without log downloads."""
import argparse
import json
import re
import subprocess
import sys


def api(endpoint, *flags):
    return json.loads(subprocess.check_output(
        ["gh", "api", "--hostname", "github.com", "--method", "GET", endpoint, *flags],
        text=True,
    ))


def collect(repo, job_id):
    if not re.fullmatch(r"[A-Za-z0-9-]+/[A-Za-z0-9_.-]+", repo) or repo.split("/")[1] in (".", ".."):
        raise ValueError("expected a GitHub.com OWNER/REPO")
    if job_id <= 0:
        raise ValueError("expected a positive Actions job ID")
    job = api(f"repos/{repo}/actions/jobs/{job_id}")
    if (job["id"] != job_id or not job.get("head_sha")
            or not job.get("run_id") or not job.get("run_attempt")):
        raise ValueError("job identity or attempt missing or mismatched")
    # Use the job's check-run link rather than assuming the two IDs coincide.
    match = re.fullmatch(
        rf"https://api\.github\.com/repos/{re.escape(repo)}/check-runs/([0-9]+)",
        job["check_run_url"], re.IGNORECASE,
    )
    if not match:
        raise ValueError("job check-run URL does not identify a check in the requested repository")
    check_id = int(match[1])
    endpoint = f"repos/{repo}/check-runs/{check_id}"
    check = api(endpoint)
    if check["id"] != check_id or check["head_sha"] != job["head_sha"]:
        raise ValueError("check-run identity or head does not match the job")
    pages = api(f"{endpoint}/annotations", "--paginate", "--slurp")
    return {
        "repository": repo,
        "job": job,
        "checkRun": check,
        "annotations": [annotation for page in pages for annotation in page],
        "logs": "not-requested",
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository", metavar="OWNER/REPO")
    parser.add_argument("job_id", type=int, help="exact Actions job database ID")
    args = parser.parse_args()
    try:
        evidence = collect(args.repository, args.job_id)
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError) as error:
        print(f"actions-job-evidence: could not collect complete API evidence: {error}", file=sys.stderr)
        return 1
    print(json.dumps(evidence, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
