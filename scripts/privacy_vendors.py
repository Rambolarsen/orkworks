"""Validate sanitized vendor scopes without opening restricted evidence."""
from datetime import date
import re

# Minimum supported routes, independent of the mutable evidence register.
REQUIRED_VENDOR_LINKS = {
    "native-codex": ("native-tools", "quota-probe", "tool-discovery", "session-catalog", "image-probe"),
    "native-claude-code": ("native-tools", "tool-discovery", "image-probe"),
    "native-copilot-cli": ("native-tools", "quota-probe", "tool-discovery"),
    "native-antigravity": ("native-tools", "quota-probe", "tool-discovery", "image-probe"),
    "native-opencode": ("native-tools", "tool-discovery", "session-catalog", "image-probe"),
    "native-custom": ("native-tools", "tool-discovery", "session-catalog"),
    "inference-codex": ("peon", "taskmaster", "provider-check"),
    "inference-claude-code": ("peon", "taskmaster", "provider-check"),
    "inference-copilot-cli": ("peon", "provider-check"),
    "inference-opencode": ("peon", "provider-check"),
    "inference-ollama": ("peon", "provider-check"),
    "inference-custom": ("peon", "provider-check"),
    "apm-cli": ("apm-check", "apm-preview", "apm-install"),
    "github-pages": ("knowledge", "site"),
    "github-raw": ("codex-catalog", "claude-catalog"),
    "github-releases": ("updates", "site"),
    "github-issues": ("issues",),
    "private-channel": ("requests",),
}

# ISO 3166-1 alpha-2, IANA tzdb public-domain iso3166.tab (2024-02-29 list).
# Pin the codes so PR and release runners use the same offline data.
COUNTRIES = frozenset("""
AD AE AF AG AI AL AM AO AQ AR AS AT AU AW AX AZ BA BB BD BE BF BG BH BI BJ
BL BM BN BO BQ BR BS BT BV BW BY BZ CA CC CD CF CG CH CI CK CL CM CN CO CR
CU CV CW CX CY CZ DE DJ DK DM DO DZ EC EE EG EH ER ES ET FI FJ FK FM FO FR
GA GB GD GE GF GG GH GI GL GM GN GP GQ GR GS GT GU GW GY HK HM HN HR HT HU
ID IE IL IM IN IO IQ IR IS IT JE JM JO JP KE KG KH KI KM KN KP KR KW KY KZ
LA LB LC LI LK LR LS LT LU LV LY MA MC MD ME MF MG MH MK ML MM MN MO MP MQ
MR MS MT MU MV MW MX MY MZ NA NC NE NF NG NI NL NO NP NR NU NZ OM PA PE PF
PG PH PK PL PM PN PR PS PT PW PY QA RE RO RS RU RW SA SB SC SD SE SG SH SI
SJ SK SL SM SN SO SR SS ST SV SX SY SZ TC TD TF TG TH TJ TK TL TM TN TO TR
TT TV TW TZ UA UG UM US UY UZ VA VC VE VG VI VN VU WF WS YE YT ZA ZM ZW
""".split())


def identifier(value):
    return isinstance(value, str) and re.fullmatch(r"[a-z][a-z0-9-]{0,63}", value)


def reference(value):
    return (isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]{2,63}", value)
            and re.search("[a-zA-Z]", value) and re.search("[0-9]", value))


def deadline(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", value):
        raise ValueError("Invalid vendor date")
    return date.fromisoformat(value)


def check_evidence(row, complete, onward=False):
    for key in ("storage", "access"):
        countries = row.get(key)
        if countries is None and not complete:
            continue
        if (not isinstance(countries, list) or not countries
                or not all(isinstance(c, str) and c in COUNTRIES for c in countries)):
            raise ValueError(f"Invalid vendor {key} locations")
    references = ("contract", "transfer", "authorization") if onward else ("contract", "transfer")
    for key in references:
        if (complete or row.get(key) is not None) and not reference(row.get(key)):
            raise ValueError(f"Missing or invalid vendor {key} reference")


def vendor_report(vendors, activities, today):
    """Return a bounded-field summary and scopes due for reassessment or notice response."""
    if not isinstance(vendors, dict):
        raise ValueError("Invalid vendor register")
    covered = set()
    due = []
    lines = ["## Vendor and subprocessor reviews", "",
             "Check private records and notices. Pending or blocked scopes have no approval.", ""]
    common = {"storage", "access", "contract", "transfer"}
    required = common | {"recipient", "activities", "status", "role", "subprocessors"}
    for key, row in sorted(vendors.items()):
        if not identifier(key) or not isinstance(row, dict) or not required <= row.keys():
            raise ValueError("Invalid vendor scope")
        status = row["status"]
        complete = status == "reviewed"
        allowed = required | {"notice_due"}
        if complete:
            allowed |= {"reviewed", "next"}
        if status not in ("pending", "blocked", "reviewed") or row.keys() - allowed:
            raise ValueError(f"Invalid vendor status or fields for {key}")
        role = row["role"]
        if role not in ("processor", "controller", "joint-controller") and (complete or role != "unresolved"):
            raise ValueError(f"Invalid vendor role for {key}")
        links = row["activities"]
        if (not isinstance(links, list) or not links or row["recipient"] == "local"
                or any(not identifier(name) or name not in activities
                       or activities[name]["recipient"] != row["recipient"] for name in links)
                or len(set(links)) != len(links)):
            raise ValueError(f"Invalid vendor activity links for {key}")
        covered.update(links)
        check_evidence(row, complete)
        chain = row["subprocessors"]
        if chain is None and not complete:
            onward = "unknown"
        else:
            if not isinstance(chain, dict):
                raise ValueError(f"Missing subprocessor inventory for {key}")
            for sub, record in chain.items():
                if (not identifier(sub) or sub == key or not isinstance(record, dict)
                        or record.keys() != common | {"authorization"}):
                    raise ValueError(f"Invalid subprocessor for {key}")
                check_evidence(record, complete=True, onward=True)
            onward = ", ".join(sorted(chain)) or "none listed"
        dates = []
        if complete:
            reviewed, next_date = deadline(row.get("reviewed")), deadline(row.get("next"))
            if reviewed > today or reviewed >= next_date:
                raise ValueError(f"Invalid review interval for {key}")
            dates.append(("review", next_date))
        if "notice_due" in row:
            dates.append(("notice", deadline(row["notice_due"])))
        if any(day <= today for _, day in dates):
            due.append(key)
        reminders = "".join(f" · {kind} {day}" for kind, day in dates)
        flag = " **DUE**" if key in due else ""
        lines.append(f"- `{key}` — {status} ({role}) · {', '.join(sorted(links))} "
                     f"· subprocessors: {onward}{reminders}{flag}")
    for scope, required in REQUIRED_VENDOR_LINKS.items():
        for activity in required:
            if scope not in vendors or activity not in vendors[scope]["activities"]:
                raise ValueError(f"Missing vendor link: {scope} / {activity}")
    missing = {name for name, row in activities.items() if row["recipient"] != "local"} - covered
    if missing:
        raise ValueError("Missing vendor coverage for " + ", ".join(sorted(missing)))
    return "\n".join(lines), due


def vendor_changes(before, after):
    """List scope IDs and field names only. Never log contract or transfer references."""
    lines = ["## Vendor register changes", ""]
    for key in sorted(before.keys() | after.keys()):
        old, new = before.get(key), after.get(key)
        if old == new:
            continue
        if not identifier(key) or (old is not None and not isinstance(old, dict)):
            raise ValueError("Invalid base vendor scope")
        if old is None or new is None:
            change = "added" if new is not None else "removed"
        else:
            if (old.get("status") == new["status"] == "reviewed"
                    and deadline(new["next"]) > deadline(old.get("next"))
                    and deadline(new["reviewed"]) <= deadline(old.get("reviewed"))):
                raise ValueError(f"Extending {key} requires a newer vendor review")
            fields = {name for name in new if new[name] != old.get(name)}
            if old.keys() - new.keys():
                fields.add("fields removed")
            change = ", ".join(sorted(fields)) or "structure changed"
        lines.append(f"- `{key}` — {change}")
    return "\n".join(lines)
