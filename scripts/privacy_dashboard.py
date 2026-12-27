"""Render validated inventory data and fixed checklist labels. Never render evidence values."""
from collections import Counter
from datetime import date
from html import escape

from privacy_vendors import reference


CHECKS = {
    "operator": ("Operator identity", "Confirm the responsible legal entity."),
    "country": ("Operator country", "Confirm jurisdiction and escalation contacts."),
    "intake": ("Monitored private intake", "Test private requests and incident reporting."),
    "notices": ("Vendor notices", "Verify subscriptions, response deadlines and backup coverage."),
    "scope": ("Release scope", "Identify the candidate builds, configurations and exclusions."),
    "roles": ("Processing decisions", "Verify roles, lawful bases, retention and transfers for each flow."),
    "dpia": ("DPIA screening", "Record the screening decision and any required assessment."),
    "rights": ("Rights exercise", "Verify access, export, deletion and recovery with synthetic records."),
    "incident": ("Incident exercise", "Verify escalation and notification routes with the responders."),
    "macos": ("macOS evidence", "Trace fresh install and upgrade with inference and refresh controls."),
    "windows": ("Windows evidence", "Trace fresh install and upgrade with inference and refresh controls."),
    "notice": ("Privacy notice", "Verify the dated notice and links on the site and in the app."),
    "decision": ("Release decision", "Record the operator decision and exclusions for the named builds."),
}


def validate_evidence(evidence):
    if not isinstance(evidence, dict) or evidence.keys() != CHECKS.keys():
        raise ValueError("Release evidence must include exactly the documented checklist keys")
    for key, value in evidence.items():
        if value is not None and not reference(value):
            raise ValueError(f"Use null or an opaque record ID for {key}")


def table(headers, rows):
    head = "".join(f'<th scope="col">{escape(h)}</th>' for h in headers)
    body = "".join("<tr>" + "".join(f'<td data-label="{escape(label)}">{escape(cell)}</td>'
                            for label, cell in zip(headers, row)) + "</tr>"
                   for row in rows)
    return f"<table><thead><tr>{head}</tr></thead><tbody>{body}</tbody></table>"


def dashboard(data, vendors, evidence, today):
    """Use the same UTC date and validated records as the processing and vendor reports."""
    validate_evidence(evidence)
    deadlines = []
    for key, row in data["reviews"].items():
        deadlines.append((date.fromisoformat(row["next"]), "Processing review", key))
    for key, row in vendors.items():
        for field, label in (("next", "Vendor review"), ("notice_due", "Vendor notice")):
            if field in row:
                deadlines.append((date.fromisoformat(row[field]), label, key))
    overdue = sum(day < today for day, _, _ in deadlines)
    due = sum(day == today for day, _, _ in deadlines)
    status = f"{overdue} overdue · {due} due today" if overdue or due else "No deadlines due"
    counts = Counter(row["status"] for row in vendors.values())
    inventory = " · ".join(f"{counts[k]} {k}" for k in ("pending", "blocked", "reviewed"))
    missing = sum(value is None for value in evidence.values())
    parts = [
        "<h1>GDPR release readiness</h1>",
        f"<p>Register snapshot · {today} UTC · {len(data['activities'])} activities</p>",
        f"<p><strong>{status}</strong> · {missing} of {len(CHECKS)} evidence items open</p>",
        "<p>This inventory does not authorize release. Check the restricted records for the exact build.</p>",
        "<h2>Review calendar</h2>",
        table(("Date (UTC)", "Action", "Scope", "Status"), [
            (day.isoformat(), label, key, "Overdue" if day < today else "Due today" if day == today else "Upcoming")
            for day, label, key in sorted(deadlines)
        ]),
        "<h2>Vendor assessments</h2>",
        f"<p>{inventory}</p>",
        "<details><summary>Show service scopes and linked activities</summary>",
        table(("Service scope", "Status", "Activities"), [
            (key, row["status"], ", ".join(sorted(row["activities"])))
            for key, row in sorted(vendors.items())
        ]),
        "</details>",
        "<h2>Operator and release evidence</h2>",
        table(("Item", "Evidence", "What to verify"), [
            (label, "Open" if evidence[key] is None else "Reference recorded", action)
            for key, (label, action) in CHECKS.items()
        ]),
    ]
    return "\n".join(parts)


def standalone(report):
    return """<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>OrkWorks · GDPR release readiness</title>
<style>
*{box-sizing:border-box}
body{margin:0;background:#f2f5f6;color:#193344;font:16px/1.5 system-ui,sans-serif}
main{max-width:980px;margin:auto;padding:clamp(16px,4vw,48px)}
header{color:#176859;font-weight:750;letter-spacing:.12em;font-size:.8rem}
h1{margin:.25em 0;font-size:clamp(1.8rem,5vw,2.7rem);letter-spacing:-.04em;line-height:1.15}
h2{margin:1.6em 0 .4em;font-size:1.2rem}
p{margin:.45em 0}
p:has(strong){background:#fff3ce;color:#644306;border-left:4px solid #ae7400;padding:12px;margin:18px 0}
table{width:100%;border-collapse:collapse;background:white;font-size:.93rem}
th,td{text-align:left;padding:10px 14px;border-bottom:1px solid #d8e2e6;vertical-align:top;overflow-wrap:anywhere}
th{background:#193344;color:white;font-size:.85rem}
td:first-child{font-weight:600}
summary{cursor:pointer;color:#126553;text-decoration:underline;padding:.5em 0;font-weight:600}
@media(max-width:600px){
  table,tbody,tr,td{display:block}
  thead{position:absolute;width:1px;height:1px;overflow:hidden;clip-path:inset(50%)}
  tr{padding:10px;border-bottom:2px solid #d8e2e6}
  td{border:0;display:grid;grid-template-columns:34% 1fr;gap:8px;padding:3px}
  td::before{content:attr(data-label);font-weight:600;color:#426273}
}
@media print{tr{break-inside:avoid}}
</style><main><header>ORKWORKS / PRIVACY</header>""" + report + "</main></html>"
