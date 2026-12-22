#!/usr/bin/env python3
"""Trust boundary for the scheduled quality audit (.github/workflows/quality-audit.yml).

The repository is public, so issue, PR and comment text can be written by
anyone. `snapshot` hands the audit agent only text from trusted authors.
`publish` runs in a separate job, checks the agent's proposed actions and is
the only step that holds a token with write access.
"""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

TRUSTED_ASSOCIATIONS = {"OWNER", "MEMBER", "COLLABORATOR"}
# Bots whose text comes from this repository's own workflows. Review bots that
# may quote a stranger's text are deliberately absent.
TRUSTED_BOTS = {"github-actions[bot]", "dependabot[bot]"}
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


def snapshot(repo, directory, fetch=pages):
    root = Path(directory)
    (root / "open").mkdir(parents=True)
    items = [i for i in fetch(f"repos/{repo}/issues?state=all&per_page=100") if trusted(i)]
    index, audits = [], []
    for item in items:
        kind = "PR" if "pull_request" in item else "issue"
        line = f"#{item['number']}\t{kind}\t{item['state']}\t{item['created_at'][:10]}\t{item['title']}"
        index.append(line)
        body = item.get("body") or ""
        if kind == "issue" and PROVENANCE in body:
            audits.append(line)
        if item["state"] != "open":
            continue
        labels = ", ".join(label["name"] for label in item.get("labels", []))
        text = [f"{line}\nupdated: {item['updated_at']}\nlabels: {labels}\n\n{body}"]
        if item.get("comments"):
            for comment in fetch(f"repos/{repo}/issues/{item['number']}/comments?per_page=100"):
                if trusted(comment):
                    text.append(
                        f"--- comment by {comment['user']['login']} at {comment['created_at']}\n{comment['body']}"
                    )
        (root / "open" / f"{item['number']}.md").write_text("\n\n".join(text) + "\n", encoding="utf-8")
    (root / "index.tsv").write_text("\n".join(index) + "\n", encoding="utf-8")
    (root / "audit-issues.tsv").write_text("\n".join(audits) + "\n", encoding="utf-8")
    budget = max(0, OPEN_AUDIT_LIMIT - sum(map(is_open_audit, items)))
    (root / "budget.txt").write_text(f"{min(budget, MAX_CREATE)}\n", encoding="utf-8")


def require(condition, message):
    if not condition:
        raise ValueError(message)


def text(value, limit, name):
    require(isinstance(value, str) and value.strip(), f"{name} is empty")
    require(len(value) <= limit, f"{name} exceeds {limit} characters")
    return value


def validate(report, skill, open_items):
    """Checks every action before any is applied. Returns (actions, deferred)."""
    require(skill in SKILLS, "unknown audit skill")
    require(isinstance(report, dict) and set(report) == {"summary", "actions"}, "unexpected report shape")
    text(report["summary"], MAX_BODY, "summary")
    require(isinstance(report["actions"], list), "actions must be a list")
    targets = {item["number"]: item for item in open_items if trusted(item) and item["state"] == "open"}
    budget = min(MAX_CREATE, max(0, OPEN_AUDIT_LIMIT - sum(map(is_open_audit, targets.values()))))
    accepted, deferred, counts, closing = [], [], {"create": 0, "comment": 0, "close": 0}, set()
    for action in report["actions"]:
        require(isinstance(action, dict), "action must be an object")
        kind = action.get("type")
        require(kind in counts, "unknown action type")
        body = text(action.get("body"), MAX_BODY, "body")
        counts[kind] += 1
        if kind == "create":
            require(set(action) == {"type", "title", "body"}, "unexpected create fields")
            title = text(action["title"], MAX_TITLE, "title")
            require("\n" not in title and "\r" not in title, "title must be one line")
            require(
                re.search(rf"^\*{PROVENANCE} \({re.escape(skill)} skill\)\.\*\s*\Z", body, re.M),
                "new issue lacks the provenance footer",
            )
            # Findings arrive most severe first, so the budget keeps the front.
            (accepted if counts[kind] <= budget else deferred).append(action)
            continue
        require(set(action) == {"type", "number", "body"}, f"unexpected {kind} fields")
        number = action["number"]
        require(type(number) is int and number in targets, "target is not an open item from a trusted author")
        if kind == "close":
            require(skill == "grooming-the-board", "only grooming-the-board may close issues")
            require("pull_request" not in targets[number], "pull requests cannot be closed")
            require(number not in closing, "issue is closed twice")
            closing.add(number)
        accepted.append(action)
    require(counts["comment"] <= MAX_COMMENT, "too many comments")
    require(counts["close"] <= MAX_CLOSE, "too many closures")
    return accepted, deferred


def apply(repo, actions, call=gh):
    done = []
    for action in actions:
        if action["type"] == "create":
            issue = call(
                "--method", "POST", f"repos/{repo}/issues",
                payload={"title": action["title"], "body": action["body"]},
            )
            done.append(f"Filed #{issue['number']}")
            continue
        path = f"repos/{repo}/issues/{action['number']}"
        call("--method", "POST", f"{path}/comments", payload={"body": action["body"]})
        if action["type"] == "close":
            call("--method", "PATCH", path, payload={"state": "closed"})
            done.append(f"Closed #{action['number']}")
        else:
            done.append(f"Commented on #{action['number']}")
    return done


def publish(repo, skill, raw, summary_path):
    # Actions drops a job output that looks like it contains a secret.
    require(raw.strip(), "the audit produced no report, or Actions withheld it")
    report = json.loads(raw)
    actions, deferred = validate(report, skill, pages(f"repos/{repo}/issues?state=open&per_page=100"))
    with open(summary_path, "a", encoding="utf-8") as summary:
        summary.write(f"## Quality audit: {skill}\n\n{report['summary']}\n")
        for action in deferred:
            summary.write(f"\n### Not filed (budget): {action['title']}\n\n{action['body']}\n")
        summary.flush()
        for line in apply(repo, actions):
            summary.write(f"\n- {line}\n")
            summary.flush()


def main():
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("snapshot").add_argument("directory")
    commands.add_parser("publish")
    options = parser.parse_args()
    repo = os.environ["GITHUB_REPOSITORY"]
    if options.command == "snapshot":
        snapshot(repo, options.directory)
        return
    try:
        publish(repo, os.environ["AUDIT_SKILL"], os.environ["AUDIT_REPORT"], os.environ["GITHUB_STEP_SUMMARY"])
    except ValueError as error:
        sys.exit(f"quality audit not published: {error}")


if __name__ == "__main__":
    main()
