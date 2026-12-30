"""Check the public inventory and a single-line PR privacy declaration."""
import argparse
import datetime
import json
import os
from pathlib import Path
import re
import subprocess

from privacy_review_dependencies import dependency_report
from privacy_dashboard import dashboard, standalone, validate_evidence
from privacy_vendors import vendor_changes, vendor_report

ROOT = Path(__file__).resolve().parents[1]
REGISTER = ROOT / "privacy/processing-register.json"


def unique_keys(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError("Duplicate register key")
    return result


def load_register(path=REGISTER):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Missing or invalid {path.name}")
    try:
        return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_keys)
    except RecursionError as error:
        raise ValueError(f"Excessive nesting in {path.name}") from error


def validate(data, *, check_evidence=True):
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
        if not check_evidence:
            continue
        evidence = (ROOT / row["evidence"]).resolve()
        if ROOT not in evidence.parents or not evidence.is_file() or evidence.suffix != ".md":
            raise ValueError(f"{name} needs repository Markdown evidence")


def declaration_lines(body, prefix="Privacy:"):
    # Ignore template comments, fenced examples and indented code.
    fence = None
    body = re.sub(r"<!--.*?(?:-->|\Z)", "", body, flags=re.S)
    html = None
    for line in body.splitlines():
        if html:
            if html.search(line):
                html = None
            continue
        if fence:
            if re.fullmatch(r" {0,3}" + fence[0] + "{" + str(len(fence)) + r",}\s*", line):
                fence = None
            continue
        opening = re.match(r" {0,3}(`{3,}|~{3,})", line)
        if opening:
            fence = opening[1]
        elif tag := re.match(r" {0,3}<(pre|code)\b[^>]*>", line, re.I):
            closing = re.compile(r"</" + tag[1] + r"\s*>", re.I)
            if not closing.search(line):
                html = closing
        elif re.match(r" {0,3}" + re.escape(prefix), line):
            yield line.strip()


def declaration(body, activities, paths):
    """Return registered IDs, an empty set for unchanged, or None for removal only."""
    declarations = list(declaration_lines(body))
    if len(declarations) != 1:
        raise ValueError("Add exactly one Privacy: line as described in privacy/README.md")
    line = declarations[0]
    if re.fullmatch(r"Privacy: unchanged - \S.*", line):
        return set()
    removal = re.fullmatch(r"Privacy: removed-unregistered - \S.*? \| Evidence: (\S.*)", line)
    if removal:
        if "privacy/processing-register.json" in paths:
            raise ValueError("Use the registered change declaration for register edits.")
        path = removal[1]
        if path not in paths or Path(path).is_absolute() or ".." in Path(path).parts:
            raise ValueError("Removal evidence must be a file changed in this PR.")
        evidence = ROOT / path
        if (evidence.is_symlink() or ROOT not in evidence.resolve().parents
                or not evidence.is_file() or not evidence.stat().st_size):
            raise ValueError("Removal evidence must be a nonempty repository file present after the change.")
        return None
    changed = re.fullmatch(r"Privacy: changed \[([a-z0-9, -]+)\] - \S.*", line)
    if not changed or any(key.strip() not in activities for key in changed[1].split(",")):
        raise ValueError("Use unchanged, changed with valid activity IDs, or removed-unregistered "
                         "with a reason and evidence. See privacy/README.md")
    return {key.strip() for key in changed[1].split(",")}


def require_decision(body, head):
    """Check a public attestation, never the private record or reviewer's identity."""
    lines = list(declaration_lines(body, "Privacy decision:"))
    decision = re.fullmatch(
        r"Privacy decision: approved ([0-9a-f]{40}) \| Evidence: ([A-Za-z0-9][A-Za-z0-9_-]{2,63})",
        lines[0]) if len(lines) == 1 else None
    if (not decision or decision[1] != head or not re.search(r"[0-9]", decision[2])
            or not re.search(r"[A-Za-z]", decision[2])):
        raise ValueError("Add one Privacy decision: approved <current PR head SHA> | Evidence: "
                         "<record ID> after review. See privacy/README.md#priority-privacy-review.")


def require_assessment(body, head):
    lines = list(declaration_lines(body, "Privacy assessment:"))
    assessment = re.fullmatch(
        r"Privacy assessment: ([0-9a-f]{40}) - \S.*", lines[0]) if len(lines) == 1 else None
    if not assessment or assessment[1] != head:
        raise ValueError("Explain the findings on one line: Privacy assessment: "
                         "<current PR head SHA> - <why processing stays unchanged>. "
                         "See privacy/README.md#assess-unchanged-processing.")


def review(body, activities, paths, *, register=None, head=None, findings=False):
    declared = declaration(body, activities, paths)
    if register is not None and report_impact(register, declared or set(), paths):
        require_decision(body, head)
    if declared is None:
        publish_report("## Unregistered processing removal\n\n"
                       "Review the cited evidence and confirm the flow stopped. "
                       "Check for remaining copies and changes to registered activities.")
        return False
    if not declared:
        if findings:
            require_assessment(body, head)
        return any(path.startswith(("apps/", "crates/", "scripts/", ".github/", "privacy/",
                                    "docs/.vitepress/", "docs/package.json", "docs/pnpm-lock",
                                    "opencode.json", ".mcp.json")) for path in paths)
    return False


def register_impact(before, after, declared):
    """Compare validated register IDs only. A record edit need not change processing."""
    lines = []

    def show(label, names):
        if names:
            lines.append(f"- {label}: " + ", ".join(f"`{name}`" for name in sorted(names)))

    def changes(section):
        old, new = before[section], after[section]
        added = new.keys() - old.keys()
        edited = {key for key in old.keys() & new.keys() if old[key] != new[key]}
        removed = old.keys() - new.keys()
        show(f"Added {section}", added)
        show(f"Edited {section}", edited)
        show(f"Removed {section}", removed)
        return added | edited | removed

    direct = changes("activities")
    linked = set()
    for section, field in (("recipients", "recipient"), ("policies", "retention"),
                           ("reviews", "review")):
        records = changes(section)
        linked.update(name for name, row in after["activities"].items() if row[field] in records)
    show("Additional activities affected by shared records", linked - direct)
    affected = direct | linked
    omitted = (affected & after["activities"].keys()) - declared
    removed = before["activities"].keys() - after["activities"].keys()
    show("Affected activities not declared", omitted)
    show("Declared without a register edit", declared - affected)
    if removed:
        lines.append("- Check remaining copies and obligations before retiring IDs.")
    if not lines:
        return "", False
    lines.extend(["", "Review the diff against privacy/README.md. Record edits can be administrative."])
    return "\n".join(["## Processing register comparison", "", *lines]), bool(omitted or removed)


def priority_changes(before, after):
    """Identify concrete register edits for review without exposing record values."""
    reasons = {}
    affected = set()
    for section, fields, link in (
        ("recipients", ("destination", "region"), "recipient"),
        ("policies", ("duration", "removal"), "retention"),
        ("reviews", (), "review"),
        ("activities", ("recipient", "retention", "review"), None),
    ):
        old, new = before[section], after[section]
        changes = {f"Added {section}": new.keys() - old.keys(),
                   f"Removed {section}": old.keys() - new.keys()}
        if section == "reviews":
            changes["Extended deadlines"] = {
                key for key in old.keys() & new.keys()
                if datetime.date.fromisoformat(new[key]["next"]) > datetime.date.fromisoformat(old[key]["next"])
            }
        for field in fields:
            changes[f"{section}.{field}"] = {
                key for key in old.keys() & new.keys() if old[key][field] != new[key][field]
            }
        changed = set().union(*changes.values())
        reasons.update((label, ids) for label, ids in changes.items() if ids)
        if link is None:
            affected.update(changed)
        else:
            for register in (before, after):
                affected.update(name for name, row in register["activities"].items()
                                if row[link] in changed)
    if affected:
        reasons["Affected activities"] = affected
    return reasons


def priority_report(reasons):
    rows = ["## Priority privacy review", "",
            "Review recipients, retention, removal and reassessment evidence for these changes.",
            "Record the decision and evidence privately. Keep personal data out of the PR.", ""]
    for label, ids in reasons.items():
        rows.append(f"- {label}: " + ", ".join(f"`{key}`" for key in sorted(ids)))
    return "\n".join(rows)


def report_impact(data, declared, paths):
    """Publish review hints and return whether the PR needs a decision."""
    before = data
    if "privacy/processing-register.json" in paths:
        today = datetime.datetime.now(datetime.timezone.utc).date()
        for key, row in data["reviews"].items():
            if datetime.date.fromisoformat(row["reviewed"]) > today:
                raise ValueError(f"Future review date for {key}")
        try:
            base = subprocess.check_output(
                ["git", "show", "HEAD^1:privacy/processing-register.json"], cwd=ROOT,
                stderr=subprocess.DEVNULL)
            before = json.loads(base, object_pairs_hook=unique_keys)
            # Removed evidence files need not exist in the PR checkout.
            validate(before, check_evidence=False)
        except (OSError, subprocess.CalledProcessError, ValueError, AttributeError):
            print("::warning::Base register unavailable or invalid. Compare processing manually.")
            return True
    priority = priority_changes(before, data)
    if priority:
        publish_report(priority_report(priority))
        for key in sorted(priority.get("Extended deadlines", ())):
            previous = datetime.date.fromisoformat(before["reviews"][key]["reviewed"])
            if datetime.date.fromisoformat(data["reviews"][key]["reviewed"]) <= previous:
                raise ValueError(f"Extending {key} requires a newer reviewed date after reassessment.")
    report, warn = register_impact(before, data, declared)
    publish_report(report)
    if warn:
        print("::warning::Review undeclared activity edits or removed IDs in the register comparison.")
    return bool(priority)


def publish_report(report):
    if report:
        print(report)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            try:
                with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
                    print(report, file=summary)
            except OSError:
                print("::warning::Could not write privacy job summary.")


# Line-based hints for common data handling APIs.
SOURCE_PATTERNS = {
    "Handler": re.compile(
        r"\b(?:ipcMain|ipc|deps)\s*\.\s*(?:handle(?:Once)?|on|once)\s*\("
        r"|\.\s*(?:route|route_service|nest_service)\s*\("),
    "IPC message": re.compile(
        r"\bipcRenderer\s*\??\.\s*(?:invoke|send|sendSync|postMessage)\s*\("
        r"|\bwebContents\s*\??\.\s*(?:send|sendToFrame|postMessage)\s*\("),
    "Outbound": re.compile(
        r"\.\s*(?:openExternal|loadURL)\s*\("
        r"|\b(?:https?|wss?)://|\b(?:fetch|fetcher|fetchImpl|backendFetch|WebSocket|EventSource|connect_async|urlopen)\s*\("
        r"|\b(?:TcpStream|UdpSocket)::connect\s*\(|\breqwest::(?:Client|get)\b"
        r"|\b(?:client|http_client|http|https|net|requests|axios)\s*\.\s*"
        r"(?:connect|request|get|post|put|patch|delete)\s*\(", re.IGNORECASE),
    # A launch site is a review prompt even if options are supplied elsewhere.
    # Avoid matching Rust task spawns and JavaScript RegExp.exec.
    "Subprocess environment": re.compile(
        r"\bCommand(?:Builder)?\s*::\s*new\s*\(|\.\s*(?:spawn_command\s*\(|spawn\s*\(\s*\))"
        r"|(?<![\w.:])(?:spawn|exec|fork)\s*\(|\b(?:spawnSync|execSync|execFile(?:Sync)?)\s*\("
        r"|\b(?:child_process|childProcess|utilityProcess|pty|cp"
        r"""|require\(\s*['"](?:node:)?child_process['"]\s*\))\s*\.\s*(?:spawn|exec|fork)\s*\("""
        r"|\bsubprocess\s*\.\s*(?:Popen|run|call|check_call|check_output|getoutput|getstatusoutput)\s*\("
        r"|\bos\s*\.\s*(?:system|popen|posix_spawnp?|(?:exec|spawn)[lv]p?e?)\s*\("
        r"|\b(?:Popen|create_subprocess_(?:exec|shell))\s*\("
        r"|\.\s*envs\s*\(\s*(?:std::)?env::vars(?:_os)?\s*\("
        r"|(?:\.\.\.|\benv\s*:|\b\w+\s*=|\bObject\.assign\(\s*{\s*}\s*,)\s*process\.env\b(?![.?\[])"
        r"|\bos\.environ\.copy\s*\(|(?:\*\*|\bdict\s*\(|\b\w+\s*=)\s*os\.environ\b(?![.\[])"),
    "Storage": re.compile(
        r"\b(?:fs::write|File::create(?:_new)?|(?:try_)?write_session(?:_file|_owned|_if_owned(?:_when)?)?"
        r"|atomic_write::(?:stage(?:_private)?|publish)|(?:file|f|tmp|staged|staging)\s*\.\s*write_all"
        r"|writeFile(?:Sync)?|appendFile(?:Sync)?|createWriteStream|write_text|write_bytes)\s*\("
        r"|\b(?:(?:localStorage|sessionStorage)\s*\.\s*setItem|indexedDB\s*\.\s*open)\s*\("
        r"|\bdocument\s*\.\s*cookie\s*=(?!=)"
        r"""|\bopen\s*\((?:[^,()]*,)?\s*(?:mode\s*=\s*)?['"](?:[wax][+bt]*|r[bt]?[+][bt]?)['"]"""
        r"|\b(?i:INSERT(?:\s+OR\s+\w+)?\s+INTO|REPLACE\s+INTO|(?:CREATE|ALTER)\s+TABLE"
        r'|UPDATE\s+[\w."]+\s+SET)\b'),
    "Logging": re.compile(
        r"\b(?:(?:(?:tracing|log)::)?(?:trace|debug|info|warn|error)|e?println)!\s*\("
        r"|\b(?:console|logger|logging)\s*\.\s*"
        r"(?:trace|debug|info|log|warn|warning|error|exception|critical)\s*\("),
    "Telemetry": re.compile(
        r"\b(?:navigator\s*\.\s*sendBeacon|crashReporter\s*\.\s*start|gtag"
        r"|metrics::(?:counter|gauge|histogram)!)\s*\("
        r"|\b(?:analytics|posthog|Sentry|telemetry)\s*\.\s*"
        r"(?:init|capture|captureException|captureMessage|identify|track|trackEvent|page)\s*\(",
        re.IGNORECASE),
}


# Track simple JavaScript bindings within a diff hunk. Match identifiers first
# and look them up in a set, without compiling patterns from untrusted code.
_JS_NAME = r"[a-zA-Z_$][\w$]*"
_ENV_BINDING = re.compile(
    r"\b(?:const|let|var)\s+(?:"
    rf"({_JS_NAME})(?:\s*:\s*NodeJS\.ProcessEnv)?|"
    rf"{{\s*env\s*(?::\s*({_JS_NAME})\s*)?}})\s*=\s*")
_ENV_VALUE = re.compile(r"process\.env\s*(?:;|//|$)")
_PROCESS_VALUE = re.compile(r"process\s*(?:;|//|$)")
_ENV_COPY = re.compile(
    rf"(?:\.\.\.|\benv\s*:|\bObject\.assign\(\s*{{\s*}}\s*,)\s*({_JS_NAME})(?=\s*[,}});]|\s*$)"
    r"|(?:^|[{,])\s*(env)(?=\s*(?:[,}]|$))")


def uses_environment_alias(line, aliases):
    if line.lstrip().startswith(("//", "/*", "*")):
        return False
    for binding in _ENV_BINDING.finditer(line):
        name = binding[1] or binding[2] or "env"
        source = _ENV_VALUE if binding[1] else _PROCESS_VALUE
        if source.match(line, binding.end()):
            aliases.add(name)
        else:
            aliases.discard(name)
    return bool(aliases) and any((match[1] or match[2]) in aliases for match in _ENV_COPY.finditer(line))


_PY_ENV_IMPORT = re.compile(r"from\s+os\s+import\s+environ\b(?:\s+as\s+(\w+))?")
_PY_OS_IMPORT = re.compile(r"import\s+os\s+as\s+(\w+)")
_PY_ASSIGNMENT = re.compile(r"(\w+)\s*=(?!=)\s*")
_PY_MAPPING = r"\w+(?:\.environ)?"
_PY_ALIAS = re.compile(
    rf"({_PY_MAPPING})(?:\.copy\(\))?\s*(?:#|$)|"
    rf"dict\(\s*({_PY_MAPPING})\s*(?:,|\)\s*(?:#|$))|"
    rf"{{\s*\*\*({_PY_MAPPING})\s*(?:,|}}\s*(?:#|$))")
_PY_COPY = re.compile(
    rf"(?<![\w.])({_PY_MAPPING})\.copy\s*\("
    r"""|(?:\*\*|\bdict\s*\(|\benv\s*=|['"]env['"]\s*:)\s*"""
    rf"({_PY_MAPPING})(?=\s*(?:[,}})#]|$))")


def uses_python_environment_alias(line, previous, aliases):
    line = line.lstrip()
    if line.startswith("#"):
        return False
    imported = _PY_ENV_IMPORT.match(line)
    if imported:
        aliases.add(imported[1] or "environ")
        return False
    module = _PY_OS_IMPORT.match(line)
    if module:
        aliases.add(module[1] + ".environ")
        return False

    copied = any((match[1] or match[2]) in aliases for match in _PY_COPY.finditer(line))
    # A multiline keyword argument can resemble a local assignment. Check
    # the argument itself for forwarding without losing the outer binding.
    if previous.partition("#")[0].rstrip().endswith(("(", ",")) or line.partition("#")[0].rstrip().endswith(","):
        return copied
    binding = _PY_ASSIGNMENT.match(line)
    if binding:
        value = _PY_ALIAS.match(line, binding.end())
        if value and (value[1] or value[2] or value[3]) in aliases:
            aliases.add(binding[1])
            return True
        aliases.discard(binding[1])
        aliases.discard(binding[1] + ".environ")
    return copied


def source_signals(line, previous=""):
    if line.lstrip().startswith(("//", "# ", "/*", "-- ")):
        return []
    if line.lstrip().startswith((".", "?.")):
        receiver = re.search(r"\b([A-Za-z_]\w*)$", previous.rstrip())
        if receiver:
            line = receiver[1] + line.lstrip()
    return [kind for kind, pattern in SOURCE_PATTERNS.items() if pattern.search(line)]


_JS_SUFFIXES = (".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".vue")
_REMOVED_ENV = "Removed environment controls"
_ENV_RECEIVER = r"(?:\w*env|environ|os\.environ|process\.env)"
_ENV_REMOVALS = {
    (".rs",): re.compile(r"\.\s*(?:env_clear|env_remove)\s*\("),
    _JS_SUFFIXES: re.compile(
        r"""(?:^|[{,])\s*(?:env|['"]env['"])\s*(?::(?!\s*NodeJS\.ProcessEnv\b)|[,}]|$)"""
        rf"|\bdelete\s+{_ENV_RECEIVER}\s*[.\[]", re.IGNORECASE),
    (".py",): re.compile(
        r"""(?:^|[(,])\s*env\s*=(?!=)|(?:^|[{,])\s*['"]env['"]\s*:"""
        rf"|\bdel\s+{_ENV_RECEIVER}\s*\[|\b{_ENV_RECEIVER}\.pop\s*\(", re.IGNORECASE),
}


_ALLOW_ADDED = "Environment allowlist additions"
_ALLOW_REMOVED = "Environment allowlist removals"
_LIST_DECLARATION = re.compile(
    r"^(?:(?:export|pub)\s+)?(?:(?:const|let|var|static)\s+)?(\w+)"
    r"(?:\s*:[^=]{1,100})?\s*=\s*(?:new\s+Set\s*\(\s*)?&?([\[({])")
_LIST_NAME = re.compile(
    r"(?:windowsProbeKeys|probeKeys|installKeys|\w*env(?:ironment)?_?(?:keys|allowlist|vars|prefixes|patterns)"
    r"|(?:allowed|safe)_?env(?:ironment)?)", re.IGNORECASE)
_BLOCKED_LIST = r"(?i:(?:blocked|denied|excluded|forbidden)_?env(?:ironment)?(?:_?keys)?)"
_FORWARD_KEY = re.compile(
    r"""\b\w*env(?:\.\w+|\[\s*["']\w+["']\s*\])\s*=(?!=)|\.\s*env\(\s*"\w+"\s*,""",
    re.IGNORECASE)


class EnvironmentKeyList:
    """Track simple literal collections on one side of one diff hunk."""

    def __init__(self, path):
        self.discovery = path == "path-withheld" or path.endswith("harness/detect.rs")
        self.closing = None
        self.key_loop = False
        self.blocked = False

    def observe(self, line):
        code = line.strip()
        if not code or code.startswith(("//", "#", "/*", "* ")):
            return False
        if not self.closing:
            declaration = _LIST_DECLARATION.match(code)
            self.blocked = bool(declaration and re.fullmatch(_BLOCKED_LIST, declaration[1]))
            loop = re.match(r"for\s+key\s+in\s+&?\[", code)
            if loop:
                self.closing = "]"
                self.key_loop = True
                code = code[loop.end():]
            elif declaration and (self.blocked or _LIST_NAME.fullmatch(declaration[1]) or
                                  (self.discovery and declaration[1] in ("COMMON", "WINDOWS"))):
                self.closing = {"[": "]", "(": ")", "{": "}"}[declaration[2]]
                self.key_loop = False
                code = code[declaration.end():]
            else:
                return bool(_FORWARD_KEY.search(code))

        entries, end, _ = code.partition(self.closing)
        if end:
            self.closing = None
        # Generic Rust key loops also iterate ordinary schema fields.
        if self.key_loop:
            return bool(re.search(r'"[A-Z_][A-Z0-9_]*"', entries))
        return bool(entries.strip(" \t,")) and not entries.lstrip().startswith(("//", "#"))


_FILTER_ADDED = "Environment filter additions"
_FILTER_REMOVED = "Environment filter removals"
_FILTER_KEY = r"(?:key|name|env_?key|env_?name|normalized)"
# Restrict ordinary comparisons to environment-shaped literals and constants.
# Rust also compares case-insensitively and can qualify a constant by module.
_ENV_IDENTIFIER = r"(?:[A-Z][A-Z0-9]*_[A-Z0-9_]+|TOKEN|SECRET|PASSWORD|ENV)"
_ENV_OPERAND = (
    rf"""(?:["'`]{_ENV_IDENTIFIER}["'`]|(?:\w+::)*{_ENV_IDENTIFIER}\b)""")
_KEY_EXPR = rf"\b(?i:{_FILTER_KEY})\b(?:\.(?:toUpperCase|to_ascii_uppercase|upper|as_str)\(\))?"
_EXACT_ENV_FILTER = re.compile(
    rf"{_KEY_EXPR}\s*[!=]==?\s*{_ENV_OPERAND}"
    # On the left the final Rust identifier is sufficient, even after ::.
    rf"""|(?:["'`]{_ENV_IDENTIFIER}["'`]|\b{_ENV_IDENTIFIER}\b)\s*[!=]==?\s*{_KEY_EXPR}"""
    rf"|\b{_BLOCKED_LIST}\.(?:has|contains|includes)\(\s*&?{_KEY_EXPR}"
    rf"|\b{_BLOCKED_LIST}\s*&\s*os\.environ\b"
    rf"|{_KEY_EXPR}\s+(?:not\s+)?in\s+{_BLOCKED_LIST}\b"
    rf"""|{_KEY_EXPR}\.eq_ignore_ascii_case\(\s*(?i:{_ENV_OPERAND})"""
    rf"|\bmatches!\(\s*{_KEY_EXPR}\s*,\s*{_ENV_OPERAND}"
    rf"|{_KEY_EXPR}\s+(?:not\s+)?in\s*[\[({{]\s*{_ENV_OPERAND}")
# Inspect literal rules as text only. Never compile a pattern from a PR.
_ENV_FILTER = re.compile(
    # Rust chains can start a new line with .starts_with after normalization.
    rf"(?:^|\b{_FILTER_KEY}(?:\.(?:toUpperCase|to_ascii_uppercase|upper)\(\))?)"
    r"""\.(?:starts|ends)_?with\s*\(\s*\(?\s*["'`](\w*)["'`]"""
    # Regex and glob tests on key-like variables, including match-all rules.
    rf"|/([^/\n]+)/[a-z]*\.test\(\s*{_FILTER_KEY}\s*\)"
    rf"""|\b(?:fnmatch(?:case)?|minimatch)\(\s*{_FILTER_KEY}\s*,\s*['"]([^'"]+)['"]"""
    rf"""|\bre\.(?:fullmatch|match|search)\(\s*r?['"]([^'"]+)['"]\s*,\s*{_FILTER_KEY}\b""",
    re.IGNORECASE)


def environment_filter(line):
    code = line.strip()
    if code.startswith(("//", "/*", "* ", "#")):
        return False
    if _EXACT_ENV_FILTER.search(code):
        return True
    for match in _ENV_FILTER.finditer(code):
        if match[1] is not None:
            # Bare lowercase names also occur frequently in file filters.
            if not match[1] or "_" in match[1] or match[1].isupper():
                return True
            continue
        literal = match[2] or match[3] or match[4]
        # A single regex anchor selects a family even without a wildcard.
        if not match[3] and re.fullmatch(r"\^[A-Z][A-Z0-9]*|[A-Z][A-Z0-9]*\$", literal):
            return True
        pattern = literal.strip("^$")
        # Skip ordinary keyboard shortcuts and extension globs.
        if "_" in pattern or pattern in ("*", ".*", ".+"):
            return True
        if re.fullmatch(r"[A-Za-z0-9]+\.?[*+?]|\.?[*?][A-Za-z0-9]+", pattern):
            return True
    return False


def removed_environment_control(path, line):
    # Python **kwargs can carry the only explicit child environment.
    if line.lstrip().startswith(("//", "#", "/*", "* ", "-- ")):
        return False
    return any(pattern.search(line) for suffixes, pattern in _ENV_REMOVALS.items()
               if path == "path-withheld" or path.endswith(suffixes))


def source_report(lines):
    counts = dict.fromkeys(SOURCE_PATTERNS, 0)
    counts.update(dict.fromkeys((_REMOVED_ENV, _ALLOW_ADDED, _ALLOW_REMOVED,
                                 _FILTER_ADDED, _FILTER_REMOVED), 0))
    samples = {kind: [] for kind in counts}

    def record(kind, path, number):
        counts[kind] += 1
        if len(samples[kind]) < 10:
            samples[kind].append(f"`{path}:{number}`")

    binary = False
    base_path = path = number = None
    for line in lines:
        if line.startswith("diff --git "):
            base_path = path = number = None
        elif line.startswith("Binary files ") and line.endswith(" differ"):
            binary = True
        elif number is None and line.startswith(("--- ", "+++ ")):
            # Never echo quoted Git paths, Markdown, workflow commands or code.
            match = re.fullmatch(r"(?:--- a/|\+\+\+ b/)([a-zA-Z0-9_./-]{1,200})", line)
            location = match[1] if match else "path-withheld"
            if line.startswith("--- "):
                base_path = location
            else:
                path = location
        elif line.startswith("@@ "):
            previous = ""
            old_path = base_path or path or "path-withheld"
            old_list = EnvironmentKeyList(old_path)
            new_list = EnvironmentKeyList(path or "path-withheld")
            # Withholding a filename must not suppress the check.
            js = path == "path-withheld" or (path and path.endswith(_JS_SUFFIXES))
            js_aliases = set() if js else None
            python = path == "path-withheld" or (path and path.endswith(".py"))
            python_aliases = {"os.environ"} if python else None
            hunk = re.match(r"@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@", line)
            base_number = int(hunk[1]) if hunk else None
            number = int(hunk[2]) if hunk else None
        elif number is not None and line.startswith("-"):
            entry = old_list.observe(line[1:])
            if (entry and old_list.blocked) or environment_filter(line[1:]):
                record(_FILTER_REMOVED, old_path, base_number)
            if entry and not old_list.blocked:
                record(_ALLOW_REMOVED, old_path, base_number)
            if removed_environment_control(old_path, line[1:]):
                record(_REMOVED_ENV, old_path, base_number)
            base_number += 1
        elif number is not None and line.startswith(("+", " ")):
            entry = new_list.observe(line[1:])
            alias_copy = js_aliases is not None and uses_environment_alias(line[1:], js_aliases)
            if python_aliases is not None and uses_python_environment_alias(line[1:], previous, python_aliases):
                alias_copy = True
            if line.startswith("+"):
                signals = source_signals(line[1:], previous)
                if (entry and new_list.blocked) or environment_filter(line[1:]):
                    signals.append(_FILTER_ADDED)
                if entry and not new_list.blocked:
                    signals.append(_ALLOW_ADDED)
                if alias_copy and "Subprocess environment" not in signals:
                    signals.append("Subprocess environment")
                for kind in signals:
                    record(kind, path, number)
            else:
                old_list.observe(line[1:])
                base_number += 1
            previous = line[1:]
            number += 1

    if not binary and not any(counts.values()):
        return ""
    rows = ["## Potential processing changes", "",
            "Check these changes against the declared activities and recipients.",
            "Counts include tests and local calls. Up to 10 locations per category.", ""]
    if counts[_FILTER_ADDED] or counts[_FILTER_REMOVED]:
        rows.append("Check which keys or credential families the filter admits or excludes. "
                    "Filter removals use base revision lines and additions use new lines.")
    if counts[_ALLOW_ADDED] or counts[_ALLOW_REMOVED]:
        rows.append("Compare permitted child settings, especially credentials. "
                    "Allowlist removals use base revision lines and additions use new lines.")
    if counts[_REMOVED_ENV]:
        rows.append("Removed environment controls use base revision line numbers. "
                    "Check whether surviving launches now inherit credentials.")
    if counts["Subprocess environment"]:
        rows.append("Check which credentials and settings each child receives. "
                    "Review inherited defaults, explicit copies and retries, even before confirmation.")
    if binary:
        rows.append("- Binary source comparison unavailable. Review manually.")
    for kind, count in counts.items():
        if count:
            rows.append(f"- {kind} ({count}): " + ", ".join(samples[kind]))
    return "\n".join(rows)


def report_source_changes():
    """Return whether source matches or an unavailable diff need assessment."""
    try:
        with subprocess.Popen(
            ["git", "diff", "--no-color", "--no-renames", "--no-ext-diff", "--no-textconv",
             "--unified=80", "--src-prefix=a/", "--dst-prefix=b/", "HEAD^1", "HEAD", "--",
             "*.rs", "*.js", "*.mjs", "*.cjs", "*.ts", "*.tsx", "*.jsx", "*.py", "*.vue", "*.sql"],
            cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            env=dict(os.environ, LC_ALL="C")) as diff:
            report = source_report(line.decode("utf-8", errors="replace").rstrip("\n")
                                   for line in diff.stdout)
            if diff.wait():
                raise subprocess.CalledProcessError(diff.returncode, "git diff")
    except (OSError, subprocess.CalledProcessError):
        print("::warning::Source comparison unavailable. Review potential data flows manually.")
        return True
    if report:
        publish_report(report)
        print("::warning::Review potential processing changes in the privacy summary.")
    return bool(report)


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


def read_blob(revision, path):
    return subprocess.check_output(["git", "cat-file", "blob", f"{revision}:{path}"],
                                   cwd=ROOT, stderr=subprocess.DEVNULL)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--quarterly", action="store_true", help="Report deadlines as of today in UTC")
    mode.add_argument("--dashboard", action="store_true", help="Write a standalone HTML readiness snapshot to stdout")
    mode.add_argument("--pr", action="store_true", help="Check the GitHub pull_request merge event")
    args = parser.parse_args()
    data = load_register()
    validate(data)
    today = datetime.datetime.now(datetime.timezone.utc).date()
    vendor_path = "privacy/vendor-reviews.json"
    vendors = load_register(ROOT / vendor_path)
    vendor_summary, vendor_due = vendor_report(vendors, data["activities"], today)
    evidence_path = ROOT / "privacy/release-readiness.json"
    if args.quarterly or args.dashboard:
        detail, due = quarterly_report(data, today)
        # Optional reporting metadata must not change the release deadline result.
        try:
            overview = dashboard(data, vendors, load_register(evidence_path), today)
        except (OSError, ValueError) as error:
            if args.dashboard:
                raise ValueError("Checklist unavailable. Validate privacy/release-readiness.json.") from error
            overview = ("# GDPR release readiness\n\n**Checklist unavailable.** "
                        "Validate privacy/release-readiness.json. Deadline checks follow.")
        if args.dashboard:
            print(standalone(overview))
            return
        report = "\n\n".join([overview, detail, vendor_summary])
        due.extend("vendor/" + key for key in vendor_due)
        print(report)
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
                print(report, file=summary)
        if due:
            raise SystemExit("Privacy review due for " + ", ".join(due))
        return
    evidence = load_register(evidence_path)
    validate_evidence(evidence)
    print(f"Validated {len(data['activities'])} processing activities")
    if args.pr:
        event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        # Checkout uses the PR merge commit. Include both sides of renamed files.
        diff = subprocess.check_output(["git", "diff", "--no-renames", "--name-status",
                                        "-z", "HEAD^1", "HEAD"], cwd=ROOT)
        body = event["pull_request"]["body"] or ""
        fields = os.fsdecode(diff).split("\0")
        changes = list(zip(fields[::2], fields[1::2]))
        paths = [path for _, path in changes]
        head = event["pull_request"].get("head", {}).get("sha")
        source_findings = report_source_changes()
        dependencies = dependency_report(changes, read_blob)
        if dependencies:
            publish_report(dependencies)
            print("::warning::Check dependency changes against processing activities and recipients.")
        if "privacy/release-readiness.json" in paths:
            publish_report(dashboard(data, vendors, evidence, today))
        if vendor_path in paths:
            added = ("A", vendor_path) in changes
            before = {} if added else json.loads(read_blob("HEAD^1", vendor_path), object_pairs_hook=unique_keys)
            publish_report(vendor_changes(before, vendors))
            publish_report(vendor_summary)
            if added and all(row["status"] == "pending" for row in vendors.values()):
                require_assessment(body, head)
            else:
                require_decision(body, head)
        if review(body, data["activities"], paths, register=data, head=head,
                  findings=source_findings or bool(dependencies)):
            print("::warning::Check the unchanged declaration against runtime, site, tooling "
                  "or configuration edits for new storage, logging or transfers.")


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        raise SystemExit(str(error)) from error
