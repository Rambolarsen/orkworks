"""Check the public inventory and a single-line PR privacy declaration."""
import argparse
import datetime
import json
import os
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parents[1]
REGISTER = ROOT / "privacy/processing-register.json"


def unique_keys(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("Duplicate register key")
    return result


def load_register():
    return json.loads(REGISTER.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)


def validate(data):
    sections = {
        "recipients": "destination region",
        "policies": "duration removal",
        "reviews": "owner role basis rights reviewed next",
        "activities": "purpose people fields trigger route access recipient retention review evidence",
    }
    for section, keys in sections.items():
        records = data.get(section)
        if not isinstance(records, dict) or not records:
            raise ValueError(f"Missing {section}")
        for name, row in records.items():
            if not re.fullmatch("[a-z][a-z0-9-]*", name) or not isinstance(row, dict):
                raise ValueError(f"Invalid entry in {section}")
            for key in keys.split():
                if not isinstance(row.get(key), str) or not row[key].strip():
                    raise ValueError(f"{section}.{name} needs {key}")
    for row in data["reviews"].values():
        if datetime.date.fromisoformat(row["reviewed"]) >= datetime.date.fromisoformat(row["next"]):
            raise ValueError("Next review must follow inventory review")
    for name, row in data["activities"].items():
        for key, target in (("recipient", "recipients"), ("retention", "policies"),
                            ("review", "reviews")):
            if row[key] not in data[target]:
                raise ValueError(f"{name} has unknown {key}")
        evidence = (ROOT / row["evidence"]).resolve()
        if ROOT not in evidence.parents or not evidence.is_file() or evidence.suffix != ".md":
            raise ValueError(f"{name} needs repository Markdown evidence")


def declaration_lines(body):
    # Ignore template comments, fenced examples and indented code.
    fence = None
    for line in re.sub(r"<!--.*?(?:-->|\Z)", "", body, flags=re.S).splitlines():
        if fence:
            if re.fullmatch(r" {0,3}" + fence[0] + "{" + str(len(fence)) + r",}\s*", line):
                fence = None
            continue
        opening = re.match(r" {0,3}(`{3,}|~{3,})", line)
        if opening:
            fence = opening[1]
        elif re.match(r" {0,3}Privacy:", line):
            yield line.strip()


def review(body, activities, paths):
    declarations = list(declaration_lines(body))
    if len(declarations) != 1:
        raise ValueError("Add exactly one Privacy: line as described in privacy/README.md")
    line = declarations[0]
    if re.fullmatch(r"Privacy: unchanged - \S.*", line):
        return any(path.startswith(("apps/", "crates/", "scripts/", ".github/", "privacy/",
                                    "docs/.vitepress/", "docs/package.json", "docs/pnpm-lock",
                                    "opencode.json", ".mcp.json")) for path in paths)
    changed = re.fullmatch(r"Privacy: changed \[([a-z0-9, -]+)\] - \S.*", line)
    if not changed or any(key.strip() not in activities for key in changed[1].split(",")):
        raise ValueError("Supply a reason and valid activity IDs for changed processing. See privacy/README.md")
    return False


def quarterly_report(data, today):
    """Render only validated IDs and dates from the public register."""
    validate(data)
    due = []
    lines = [
        f"# Processing review for {today}",
        "",
        "Open privacy/processing-register.json at the run commit for owners and evidence.",
        "Keep agreements, personal data and decisions in restricted records.",
        "",
        "- Compare actual handlers, fields and destinations with every activity below.",
        "- Check vendor terms, subprocessors, training use, regions and transfer safeguards.",
        "- Confirm retention, erasure, backup recovery and rights evidence.",
        "- Resolve notice and risk changes before activation. Update dates by reviewed PR only.",
    ]
    for key, row in sorted(data["reviews"].items()):
        reviewed = datetime.date.fromisoformat(row["reviewed"])
        deadline = datetime.date.fromisoformat(row["next"])
        if reviewed > today:
            raise ValueError(f"Future review date for {key}")
        status = "Upcoming"
        if deadline <= today:
            due.append(key)
            status = "Due today" if deadline == today else "Overdue"
        lines.extend([
            "", f"## {key} — {status}", "",
            f"Last inventory review {reviewed} · Next review {deadline}", "",
            "| Activity | Recipient | Retention policy |", "| --- | --- | --- |",
        ])
        for name, activity in sorted(data["activities"].items()):
            if activity["review"] == key:
                lines.append(f"| `{name}` | `{activity['recipient']}` | `{activity['retention']}` |")
    return "\n".join(lines), due


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--quarterly", action="store_true", help="Report deadlines as of today in UTC")
    mode.add_argument("--pr", action="store_true", help="Check the GitHub pull_request merge event")
    args = parser.parse_args()
    data = load_register()
    if args.quarterly:
        report, due = quarterly_report(data, datetime.datetime.now(datetime.timezone.utc).date())
        print(report)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
                print(report, file=summary)
        if due:
            raise SystemExit("Privacy review due for " + ", ".join(due))
        return
    validate(data)
    print(f"Validated {len(data['activities'])} processing activities")
    if args.pr:
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        # Checkout uses the PR merge commit. Include both sides of renamed files.
        diff = subprocess.check_output(["git", "diff", "--no-renames", "--name-only",
                                        "-z", "HEAD^1", "HEAD"], cwd=ROOT)
        if review(event["pull_request"]["body"] or "", data["activities"], os.fsdecode(diff).split("\0")):
            print("::warning::Check the unchanged declaration against runtime, site, tooling "
                  "or configuration edits for new storage, logging or transfers.")


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        raise SystemExit(str(error)) from error
