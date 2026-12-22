#!/usr/bin/env python3
"""Trust boundary for the scheduled quality audit (.github/workflows/quality-audit.yml).

The repository is public, so issue, PR and comment text can be written by
anyone. `snapshot` hands the audit agent only text from trusted authors.
`publish` runs in a separate job, checks the agent's proposed actions and is
the only step that holds a token with write access.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

TRUSTED_ASSOCIATIONS = {"OWNER", "MEMBER", "COLLABORATOR"}
# Only this repository's own workflows. Review bots may quote a stranger, and
# Dependabot copies upstream release notes, so both are deliberately absent.
TRUSTED_BOTS = {"github-actions[bot]"}
SKILLS = (
    "surfacing-blind-spots",
    "auditing-test-honesty",
    "walking-failure-paths",
    "grooming-the-board",
    "auditing-signal-vs-noise",
)
PROVENANCE = "Provenance: quality-audit"
OPEN_AUDIT_LIMIT = 10
MAX_CREATE = 5
MAX_COMMENT = 20
MAX_CLOSE = 10
MAX_TITLE = 256
MAX_BODY = 20_000
MAX_REPORT_BYTES = 2_000_000
MAX_DIFF_BYTES = 200_000


def trusted(item):
    user = item.get("user") or {}
    if user.get("type") == "Bot":
        return user.get("login") in TRUSTED_BOTS
    return item.get("author_association") in TRUSTED_ASSOCIATIONS


def is_open_audit(item):
    return (
        item["state"] == "open"
        and "pull_request" not in item
        and PROVENANCE in (item.get("body") or "")
    )


def gh(*args, payload=None):
    result = subprocess.run(
        ["gh", "api", *args, *(["--input", "-"] if payload is not None else [])],
        input=None if payload is None else json.dumps(payload),
        stdout=subprocess.PIPE,
        text=True,
        check=True,
    )
    return json.loads(result.stdout)


def pages(path):
    return [item for page in gh("--paginate", "--slurp", path) for item in page]


def git(*args):
    return subprocess.run(
        ["git", *args], stdout=subprocess.PIPE, check=True
    ).stdout.decode("utf-8", "replace")


def item_text(item, line, repo, fetch):
    labels = ", ".join(label["name"] for label in item.get("labels", []))
    parts = [f"{line}\nupdated: {item['updated_at']}\nlabels: {labels}\n\n{item.get('body') or ''}"]
    if item.get("comments"):
        for comment in fetch(f"repos/{repo}/issues/{item['number']}/comments?per_page=100"):
            if trusted(comment):
                parts.append(
                    f"--- comment by {comment['user']['login']} at {comment['created_at']}\n{comment['body']}"
                )
    return "\n\n".join(parts) + "\n"


def snapshot(repo, directory, fetch=pages, run_git=git):
    """Expects stranded-branches.tsv (branch, age, PR records) in `directory`."""
    root = Path(directory)
    for name in ("open", "closed", "branches"):
        (root / name).mkdir()
    stranded = [line.split("\t") for line in (root / "stranded-branches.tsv").read_text().splitlines()]
    stranded = [row for row in stranded if len(row) == 3]
    branch_prs = {int(number) for row in stranded for number in re.findall(r"#(\d+)", row[2])}

    items = [i for i in fetch(f"repos/{repo}/issues?state=all&per_page=100") if trusted(i)]
    index, audits = [], []
    for item in items:
        kind = "PR" if "pull_request" in item else "issue"
        line = f"#{item['number']}\t{kind}\t{item['state']}\t{item['created_at'][:10]}\t{item['title']}"
        index.append(line)
        audit = kind == "issue" and PROVENANCE in (item.get("body") or "")
        if audit:
            audits.append(line)
        # Closed records matter where they hold a decision the audit must respect.
        if item["state"] == "open" or audit or item["number"] in branch_prs:
            target = root / ("open" if item["state"] == "open" else "closed") / f"{item['number']}.md"
            target.write_text(item_text(item, line, repo, fetch), encoding="utf-8")
    (root / "index.tsv").write_text("\n".join(index) + "\n", encoding="utf-8")
    (root / "audit-issues.tsv").write_text("\n".join(audits) + "\n", encoding="utf-8")
    budget = max(0, OPEN_AUDIT_LIMIT - sum(map(is_open_audit, items)))
    (root / "budget.txt").write_text(f"{min(budget, MAX_CREATE)}\n", encoding="utf-8")

    # A squash subject is the PR title, which an outside contributor may have
    # written. Export only the PR number; index.tsv has the trusted titles.
    commits = []
    # Not splitlines(): a title may contain other Unicode line separators.
    for line in run_git("log", "-1000", "--date=short", "--format=%h %ad %s", "origin/main").split("\n"):
        commit = re.match(r"([0-9a-f]+ \d{4}-\d\d-\d\d)(?: |$)", line)
        if commit:
            number = re.search(r"\(#(\d+)\)$", line)
            commits.append(commit.group(1) + (f" #{number.group(1)}" if number else ""))
    (root / "commits.txt").write_text("\n".join(commits) + "\n", encoding="utf-8")
    for branch, _, _ in stranded:
        if branch.startswith("dependabot/"):
            continue
        try:
            diff = run_git(
                "diff", "--no-ext-diff", "--no-textconv", "--stat", "--patch", f"origin/main...origin/{branch}"
            )
        except subprocess.CalledProcessError:
            # The signed catalog branches deliberately share no history with main.
            diff = "No diff: this branch shares no history with main.\n"
        (root / "branches" / (branch.replace("/", "__") + ".diff")).write_text(
            diff[:MAX_DIFF_BYTES] + ("\n[truncated]\n" if len(diff) > MAX_DIFF_BYTES else ""), encoding="utf-8"
        )


def require(condition, message):
    if not condition:
        raise ValueError(message)


def text(value, limit, name):
    require(isinstance(value, str) and value.strip(), f"{name} is empty")
    require(len(value) <= limit, f"{name} exceeds {limit} characters")
    return value


def check_report(report):
    require(isinstance(report, dict) and set(report) == {"summary", "actions"}, "unexpected report shape")
    summary = report["summary"]
    require(isinstance(summary, str) and summary.strip(), "summary is empty")
    require(isinstance(report["actions"], list), "actions must be a list")
    if len(summary) > MAX_BODY:
        report = {**report, "summary": summary[:MAX_BODY] + "\n\n[truncated]"}
    return report


def collect(execution_file, output, secrets):
    """Moves the agent's report to a file: job outputs and variables are too small."""
    messages = json.loads(Path(execution_file).read_text(encoding="utf-8"))
    results = [m for m in messages if isinstance(m, dict) and m.get("type") == "result"]
    require(len(results) == 1, "expected exactly one agent result")
    encoded = json.dumps(check_report(results[0].get("structured_output")))
    require(len(encoded) <= MAX_REPORT_BYTES, "report is too large")
    require(not any(secret and secret in encoded for secret in secrets), "report contains a credential")
    Path(output).write_text(encoded, encoding="utf-8")


def check_action(action, skill, targets):
    require(isinstance(action, dict), "action must be an object")
    kind = action.get("type")
    require(kind in ("create", "comment", "close"), "unknown action type")
    body = text(action.get("body"), MAX_BODY, "body")
    if kind == "create":
        require(set(action) == {"type", "title", "body"}, "unexpected create fields")
        title = text(action["title"], MAX_TITLE, "title")
        require("\n" not in title and "\r" not in title, "title must be one line")
        require(
            re.search(rf"^\*{PROVENANCE} \({re.escape(skill)} skill\)\.\*\s*\Z", body, re.M),
            "new issue lacks the provenance footer",
        )
        return
    require(set(action) == {"type", "number", "body"}, f"unexpected {kind} fields")
    number = action["number"]
    require(type(number) is int and number in targets, "target is not an open item from a trusted author")
    if kind == "close":
        require(skill == "grooming-the-board", "only grooming-the-board may close issues")
        require("pull_request" not in targets[number], "pull requests cannot be closed")


def marker(run, index):
    return f"<!-- quality-audit-action: {run}-{index} -->"


def report_id(raw):
    # Identifies the report, not the workflow run: re-running every job yields a
    # new report whose actions must not be mistaken for the old ones.
    return hashlib.sha256(raw.encode("utf-8")).hexdigest()[:16]


def plan(report, skill, run, items):
    """Splits actions into (index, action) to apply and (action, reason) to skip."""
    require(skill in SKILLS, "unknown audit skill")
    ours = [item for item in items if trusted(item)]
    targets = {item["number"]: item for item in ours if item["state"] == "open"}
    # A re-run replays the same report, so issues it already filed are skipped.
    filed = {
        index for index in range(len(report["actions"]))
        if any(marker(run, index) in (item.get("body") or "") for item in ours)
    }
    left = {
        "create": min(MAX_CREATE - len(filed), OPEN_AUDIT_LIMIT - sum(map(is_open_audit, targets.values()))),
        "comment": MAX_COMMENT,
        "close": MAX_CLOSE,
    }
    accepted, skipped = [], []
    for index, action in enumerate(report["actions"]):
        if index in filed:
            skipped.append((action, "already filed by this run"))
            continue
        kind = action.get("type") if isinstance(action, dict) else None
        try:
            check_action(action, skill, targets)
            # Findings arrive most severe first, so each limit keeps the front.
            require(left[kind] > 0, f"over the {kind} limit")
            accepted.append((index, action))
        except ValueError as error:
            skipped.append((action, str(error)))
            if kind == "create":
                continue
        # Comments and closures use their slot even when refused. Otherwise a
        # re-run, which finds the first closures done, would close further ones.
        if kind in left:
            left[kind] -= 1
    return accepted, skipped


def apply(repo, run, index, action, call=gh, fetch=pages):
    body = f"{action['body']}\n\n{marker(run, index)}"
    if action["type"] == "create":
        issue = call("--method", "POST", f"repos/{repo}/issues", payload={"title": action["title"], "body": body})
        return f"Filed #{issue['number']}"
    path = f"repos/{repo}/issues/{action['number']}"
    comments = fetch(f"{path}/comments?per_page=100")
    if not any(trusted(comment) and marker(run, index) in comment["body"] for comment in comments):
        call("--method", "POST", f"{path}/comments", payload={"body": body})
    if action["type"] == "close":
        call("--method", "PATCH", path, payload={"state": "closed"})
        return f"Closed #{action['number']}"
    return f"Commented on #{action['number']}"


def publish(repo, skill, report_file, summary_path, call=gh, fetch=pages):
    """Returns the number of actions GitHub refused; one failure never stops the rest."""
    raw = Path(report_file).read_text(encoding="utf-8")
    require(len(raw) <= MAX_REPORT_BYTES, "report is too large")
    report, run = check_report(json.loads(raw)), report_id(raw)
    failures = 0
    with open(summary_path, "a", encoding="utf-8") as summary:
        def write(value):
            summary.write(value + "\n")
            summary.flush()

        write(f"## Quality audit: {skill}\n\n{report['summary']}\n")
        accepted, skipped = plan(report, skill, run, fetch(f"repos/{repo}/issues?state=all&per_page=100"))
        for index, action in accepted:
            try:
                write(f"- {apply(repo, run, index, action, call, fetch)}")
            except subprocess.CalledProcessError:
                failures += 1
                write(f"- FAILED: {action['type']} {action.get('title') or action.get('number')}")
        for action, reason in skipped:
            write(f"\n### Not applied: {reason}\n\n```json\n{json.dumps(action, indent=2)[:4000]}\n```")
    return failures


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("snapshot").add_argument("directory")
    collector = commands.add_parser("collect")
    collector.add_argument("execution_file")
    collector.add_argument("output")
    commands.add_parser("publish").add_argument("report")
    options = parser.parse_args()
    env = os.environ
    try:
        if options.command == "snapshot":
            snapshot(env["GITHUB_REPOSITORY"], options.directory)
        elif options.command == "collect":
            secrets = [env.get(name) for name in ("AUDIT_AUTH", "AUDIT_API_KEY", "GH_TOKEN")]
            collect(options.execution_file, options.output, secrets)
        else:
            failures = publish(
                env["GITHUB_REPOSITORY"], env["AUDIT_SKILL"], options.report, env["GITHUB_STEP_SUMMARY"]
            )
            if failures:
                sys.exit(f"{failures} action(s) failed; re-running this job retries only those")
    except ValueError as error:
        sys.exit(f"quality audit {options.command} refused: {error}")


if __name__ == "__main__":
    main()
