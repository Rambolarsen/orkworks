#!/usr/bin/env python3
"""Disposable Antigravity artifact identity diagnostic; never launches a harness."""
import argparse
import getpass
import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import shlex
import shutil
import stat
import sys
import tempfile
import uuid
import warnings

MAX_INPUT = 64 * 1024
MAX_RECEIPT = 2048
MAX_RECORDS = 128
EVENTS = ("SessionStart", "PreInvocation", "Stop")
ROLES = ("root", "child", "peer", "reset")
PHASES = ROLES + ("resume",)
KNOWN_FIELDS = ("conversationId", "artifactDirectoryPath", "workspacePaths", "cwd",
                "hookEventName", "invocationNum", "fullyIdle", "parentConversationId",
                "rootConversationId", "isSubagent")
METADATA_FIELDS = {"summary", "updatedAt", "requestFeedback", "userFacing"}
PREFIX = "orkworks-antigravity-artifact-fixture-"


def unique_object(pairs):
    output = {}
    for key, value in pairs:
        if key in output:
            raise ValueError("duplicate field")
        output[key] = value
    return output


def parse_payload(raw):
    if len(raw) > MAX_INPUT:
        raise ValueError("input limit")
    payload = json.loads(raw, object_pairs_hook=unique_object)
    if not isinstance(payload, dict):
        raise ValueError("not an object")
    return payload


def native_uuid(value):
    if not isinstance(value, str) or len(value) != 36 or str(uuid.UUID(value)) != value:
        raise ValueError("invalid native identity")
    return value


def tag(key, value, domain=b"native:"):
    # UUIDs are not passwords, but the operator's non-echoing input is private.
    # Use a slow, domain-separated derivation even for these equality-only tags.
    return hashlib.pbkdf2_hmac("sha256", native_uuid(value).encode(),
                               key + domain, 600_000).hex()


def optional_tag(key, value, domain=b"native:"):
    try:
        return tag(key, value, domain)
    except (ValueError, TypeError):
        return None


def reduce_payload(event, payload, key, phase, workspace, home, *,
                   session_id=None, report_token_present=False):
    if event not in EVENTS or phase not in PHASES or not isinstance(payload, dict):
        raise ValueError("invalid observation")
    identity = native_uuid(payload.get("conversationId"))
    expected = Path(".gemini", "antigravity-cli", "brain", identity)
    artifact = payload.get("artifactDirectoryPath")
    paths = payload.get("workspacePaths")
    invocation = payload.get("invocationNum")
    return {
        "event": event,
        "phase": phase,
        "conversationTag": tag(key, identity),
        "parentTag": optional_tag(key, payload.get("parentConversationId")),
        "rootTag": optional_tag(key, payload.get("rootConversationId")),
        # Correlate the session identity, not the bearer credential. A shared
        # environment is not proof of delivery or top-level ownership.
        "reportSessionTag": optional_tag(key, session_id, b"report-session:"),
        "reportTokenPresent": report_token_present is True,
        "knownFields": [field for field in KNOWN_FIELDS if field in payload],
        "artifactDirectoryMatches": artifact in (str(home / expected), "~/" + str(expected)),
        "workspaceMatches": isinstance(paths, list) and str(workspace) in paths,
        "cwdMatches": payload.get("cwd") == str(workspace),
        "hookEventMatches": payload.get("hookEventName") == event
            if "hookEventName" in payload else None,
        "firstInvocation": invocation == 0 if type(invocation) is int else None,
        "fullyIdle": payload.get("fullyIdle") if type(payload.get("fullyIdle")) is bool else None,
        "isSubagent": payload.get("isSubagent") if type(payload.get("isSubagent")) is bool else None,
    }


def valid_tag(value):
    return isinstance(value, str) and re.fullmatch(r"[0-9a-f]{64}", value) is not None


def summarize(records, marks):
    if len(records) > MAX_RECORDS or any(role not in ROLES or not valid_tag(value)
                                         for role, value in marks.items()):
        raise ValueError("invalid evidence")
    if len(set(marks.values())) != len(marks):
        raise ValueError("ambiguous labels")
    labels = {value: role for role, value in marks.items()}

    def identify(value):
        if not valid_tag(value):
            return "unavailable"
        return labels.get(value, "unmarked")

    root_report_sessions = {
        row["reportSessionTag"] for row in records
        if row.get("phase") == "root" and identify(row.get("conversationTag")) == "root" and
        valid_tag(row.get("reportSessionTag"))
    }
    events = []
    for row in records:
        if row.get("event") not in EVENTS or row.get("phase") not in PHASES:
            raise ValueError("invalid receipt")
        if row.get("invalidPayload") is True:
            events.append({"event": row["event"], "phase": row["phase"], "invalidPayload": True})
            continue
        event = {
            "event": row["event"], "phase": row["phase"],
            "conversation": identify(row.get("conversationTag")),
            "parentConversation": identify(row.get("parentTag")),
            "rootConversation": identify(row.get("rootTag")),
            "knownFields": [f for f in KNOWN_FIELDS if f in row.get("knownFields", [])],
            "sameReportSessionAsRoot": (
                row["reportSessionTag"] in root_report_sessions
                if len(root_report_sessions) == 1 and valid_tag(row.get("reportSessionTag"))
                else None
            ),
            "reportTokenPresent": row.get("reportTokenPresent") is True,
        }
        for field in ("artifactDirectoryMatches", "workspaceMatches", "cwdMatches",
                      "hookEventMatches", "firstInvocation", "fullyIdle", "isSubagent"):
            event[field] = row.get(field) if type(row.get(field)) is bool else None
        events.append(event)
    return {
        "authority": "diagnostic-only", "rootScope": "unverified",
        "limitReached": len(records) >= MAX_RECORDS,
        "rootReportSessionAmbiguous": len(root_report_sessions) > 1,
        "markedRoles": [role for role in ROLES if role in marks],
        "events": events,
    }


def marker(role, nonce):
    if role not in ROLES or not re.fullmatch(r"[a-zA-Z0-9-]{1,64}", nonce):
        raise ValueError("invalid marker")
    return f"orkworks-fixture-{role}-{nonce}.md", f"# OrkWorks fixture {role}\n\n{nonce}\n".encode()


def open_directory(path, *, dir_fd=None, private=False):
    descriptor = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=dir_fd)
    info = os.fstat(descriptor)
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or (
        private and stat.S_IMODE(info.st_mode) & 0o077
    ):
        os.close(descriptor)
        raise OSError("unowned or unsafe directory")
    return descriptor


def read_leaf(directory, name, limit, *, private=False):
    descriptor = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory)
    with os.fdopen(descriptor, "rb") as source:
        before = os.fstat(source.fileno())
        if not stat.S_ISREG(before.st_mode) or before.st_nlink != 1 or before.st_uid != os.geteuid():
            raise OSError("unsafe file")
        if private and stat.S_IMODE(before.st_mode) & 0o077:
            raise OSError("unsafe private file")
        if before.st_size > limit:
            raise ValueError("file limit")
        raw = source.read(limit + 1)
        after = os.fstat(source.fileno())
        named = os.stat(name, dir_fd=directory, follow_symlinks=False)
        stamp = lambda info: (info.st_dev, info.st_ino, info.st_size,
                              info.st_mtime_ns, info.st_ctime_ns, info.st_nlink)
        if len(raw) > limit or stamp(before) != stamp(after) or stamp(after) != stamp(named):
            raise ValueError("changed or oversized file")
        return raw


def verify_marker(home, identity, role, nonce):
    identity = native_uuid(identity)
    name, body = marker(role, nonce)
    directory = open_directory(home)
    try:
        for part in (".gemini", "antigravity-cli", "brain", identity):
            child = open_directory(part, dir_fd=directory)
            os.close(directory)
            directory = child
        if read_leaf(directory, name, 4096) != body:
            raise ValueError("not the known fixture marker")
        metadata = parse_payload(read_leaf(directory, name + ".metadata.json", 16 * 1024))
        return {
            "bodyMatches": True,
            "userFacing": metadata.get("userFacing") is True,
            "observedMetadataShape": set(metadata) == METADATA_FIELDS and
                type(metadata.get("requestFeedback")) is bool and
                isinstance(metadata.get("summary"), str) and
                isinstance(metadata.get("updatedAt"), str) and
                type(metadata.get("userFacing")) is bool,
        }
    finally:
        os.close(directory)


def encode(data):
    raw = (json.dumps(data, separators=(",", ":")) + "\n").encode()
    if len(raw) > MAX_RECEIPT:
        raise ValueError("receipt limit")
    return raw


def exclusive_write(directory, name, raw):
    fd = os.open(name, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW,
                 0o600, dir_fd=directory)
    with os.fdopen(fd, "wb") as output:
        output.write(raw)


def write_receipt(directory, record):
    raw = encode(record)
    for slot in range(MAX_RECORDS):
        try:
            exclusive_write(directory, f"event-{slot:03}.json", raw)
            return
        except FileExistsError:
            continue


def replace_control(directory, name, raw):
    temporary = ".pending-" + uuid.uuid4().hex
    exclusive_write(directory, temporary, raw)
    try:
        os.replace(temporary, name, src_dir_fd=directory, dst_dir_fd=directory)
    finally:
        try:
            os.unlink(temporary, dir_fd=directory)
        except FileNotFoundError:
            pass


def prepare():
    root = Path(tempfile.mkdtemp(prefix=PREFIX)).resolve()
    workspace = root / "workspace"
    state = root / "state"
    workspace.mkdir(mode=0o700)
    state.mkdir(mode=0o700)
    script = root / "collector.py"
    shutil.copyfile(Path(__file__), script)
    os.chmod(script, 0o700)
    directory = open_directory(state, private=True)
    nonce = uuid.uuid4().hex[:16]
    try:
        exclusive_write(directory, "key", os.urandom(32))
        exclusive_write(directory, "nonce", nonce.encode())
        exclusive_write(directory, "phase", b"root")
    finally:
        os.close(directory)
    agents = workspace / ".agents"
    agents.mkdir(mode=0o700)
    hooks = {event: [{
        "type": "command",
        "command": shlex.join([sys.executable, "-I", "-S", "-B", str(script), "record", event]),
        "timeout": 5,
    }] for event in EVENTS}
    (agents / "hooks.json").write_text(json.dumps({"orkworks-artifact-fixture-only": hooks}, indent=2))
    print(f"Disposable fixture: {root}")
    print(f"Workspace: {workspace}")
    print("No native tool started. Create these harmless native Markdown artifacts in the matching phases:")
    for role in ROLES:
        name, content = marker(role, nonce)
        print(f"{role}: {name} | content={content.decode()!r}")


def fixture_state():
    root = Path(__file__).absolute().parent
    if not root.name.startswith(PREFIX) or Path(__file__).name != "collector.py":
        raise ValueError("run only inside a prepared fixture")
    outer = open_directory(root, private=True)
    try:
        inner = open_directory("state", dir_fd=outer, private=True)
    finally:
        os.close(outer)
    return root, inner


def user_home():
    # Do not derive the native namespace from a tool-supplied HOME.
    return Path(pwd.getpwuid(os.geteuid()).pw_dir).resolve(strict=True)


def run(args):
    if args.command == "prepare":
        prepare()
        return
    root, directory = fixture_state()
    try:
        key = read_leaf(directory, "key", 32, private=True)
        if len(key) != 32:
            raise ValueError("invalid key")
        phase = read_leaf(directory, "phase", 16, private=True).decode()
        if phase not in PHASES:
            raise ValueError("invalid phase")
        if args.command == "phase":
            replace_control(directory, "phase", args.phase.encode())
        elif args.command == "record":
            try:
                payload = parse_payload(sys.stdin.buffer.read(MAX_INPUT + 1))
                record = reduce_payload(
                    args.event, payload, key, phase, root / "workspace", user_home(),
                    session_id=os.environ.get("ORKWORKS_SESSION_ID"),
                    report_token_present="ORKWORKS_REPORT_TOKEN" in os.environ,
                )
            except (ValueError, TypeError, RecursionError):
                record = {"phase": phase, "event": args.event, "invalidPayload": True}
            write_receipt(directory, record)
        elif args.command == "mark":
            nonce = read_leaf(directory, "nonce", 64, private=True).decode()
            if not sys.stdin.isatty():
                raise ValueError("interactive operator confirmation required")
            with warnings.catch_warnings():
                warnings.simplefilter("error", getpass.GetPassWarning)
                native = native_uuid(getpass.getpass("Native UUID of the matching fixture artifact (private): "))
            if input("Confirmed in this role's native artifact panel? [yes/no] ") != "yes":
                raise ValueError("no confirmation")
            evidence = verify_marker(user_home(), native, args.role, nonce)
            token = tag(key, native)
            for role in ROLES:
                try:
                    saved = parse_payload(read_leaf(directory, f"mark-{role}.json", MAX_RECEIPT, private=True))
                except FileNotFoundError:
                    continue
                if (role == args.role) != (saved.get("tag") == token):
                    raise ValueError("ambiguous role or changed identity")
            replace_control(directory, f"mark-{args.role}.json",
                            encode({"tag": token, "evidence": evidence}))
            print(json.dumps(evidence))
        elif args.command == "report":
            marks, evidence, records = {}, {}, []
            for role in ROLES:
                try:
                    saved = parse_payload(read_leaf(directory, f"mark-{role}.json", MAX_RECEIPT, private=True))
                except FileNotFoundError:
                    continue
                marks[role] = saved.get("tag")
                evidence[role] = {k: saved["evidence"].get(k) is True
                                  for k in ("bodyMatches", "userFacing", "observedMetadataShape")}
            for slot in range(MAX_RECORDS):
                try:
                    records.append(parse_payload(read_leaf(
                        directory, f"event-{slot:03}.json", MAX_RECEIPT, private=True)))
                except FileNotFoundError:
                    continue
            result = summarize(records, marks)
            result["artifactEvidence"] = evidence
            print(json.dumps(result, indent=2))
    finally:
        os.close(directory)


class QuietParser(argparse.ArgumentParser):
    def error(self, message):
        # Do not echo incorrectly supplied native IDs or paths.
        self.exit(2, "Invalid fixture operation.\n")


def main():
    parser = QuietParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("prepare")
    commands.add_parser("report")
    commands.add_parser("phase").add_argument("phase", choices=PHASES)
    commands.add_parser("mark").add_argument("role", choices=ROLES)
    commands.add_parser("record").add_argument("event", choices=EVENTS)
    args = parser.parse_args()
    try:
        run(args)
    except (OSError, EOFError, ValueError, TypeError, KeyError, RecursionError, getpass.GetPassWarning):
        if args.command == "record":
            return  # Hook output is never used to steer the agent.
        print("Fixture operation unavailable; no evidence accepted.", file=sys.stderr)
        raise SystemExit(2)


if __name__ == "__main__":
    main()
