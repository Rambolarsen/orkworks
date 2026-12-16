#!/usr/bin/env python3
"""Read-only diagnostic helper for silent Claude Code hook failures.

Identifies the effective hook owner for a given Claude hook event across
repository, workspace-local, and user settings files, and optionally runs a
bounded synthetic invocation that distinguishes pre-startup failures from
processing failures while retaining only event, owner, stage, and exit metadata.
"""
import argparse
import json
import os
import shlex
import subprocess
import sys
from pathlib import Path

ORKWORKS_MARKER_PREFIX = "orkworks:harness-integration:"
SHELL_NAMES = {"sh", "bash", "zsh", "dash", "pwsh", "powershell", "powershell.exe"}
SAFE_ENV_KEYS = ("PATH", "HOME", "TMPDIR", "TEMP", "TMP", "SYSTEMROOT", "COMSPEC")


def _classify_owner(source_scope, hook_entry):
    command = hook_entry.get("command") if isinstance(hook_entry, dict) else ""
    args = hook_entry.get("args") if isinstance(hook_entry, dict) else None
    tokens = []
    if isinstance(command, str):
        tokens.append(command)
    if isinstance(args, list):
        tokens.extend(item for item in args if isinstance(item, str))
    if any(ORKWORKS_MARKER_PREFIX in token for token in tokens):
        return "orkworks-managed"
    if source_scope == "repo-checked-in":
        return "repo-checked-in"
    return "external"


def _clean_probe_env(workspace_root=None):
    env = {}
    for key in SAFE_ENV_KEYS:
        value = os.environ.get(key)
        if value is not None:
            env[key] = value
    if workspace_root is not None:
        env["CLAUDE_PROJECT_DIR"] = str(workspace_root)
    return env


def _build_argv(hook_entry):
    command = hook_entry.get("command")
    if not isinstance(command, str) or not command.strip():
        return None
    args = hook_entry.get("args")
    if isinstance(args, list) and all(isinstance(item, str) for item in args):
        return [command, *args]
    if any(ch in command for ch in ("$", "|", ";", "&", ">", "<", "`")):
        return ["/bin/sh", "-c", command]
    try:
        tokens = shlex.split(command)
    except ValueError:
        return None
    return tokens or None


def _missing_script_for_shell(argv):
    if len(argv) < 2:
        return False
    program_name = Path(argv[0]).name.lower()
    if program_name not in SHELL_NAMES:
        return False
    for token in argv[1:]:
        if token in ("-c", "-Command", "-EncodedCommand"):
            return False
        if token.startswith("-"):
            continue
        if "$" in token or "%" in token:
            return False
        candidate = Path(token)
        return not candidate.exists()
    return False


def probe_hook(hook_entry, *, event, timeout=5, workspace_root=None):
    argv = _build_argv(hook_entry)
    if not argv:
        return {"event": event, "stage": "pre-startup", "exitCode": 127, "stderrPresent": False}
    if _missing_script_for_shell(argv):
        return {"event": event, "stage": "pre-startup", "exitCode": 127, "stderrPresent": False}

    synthetic_payload = json.dumps(
        {"hook_event_name": event, "session_id": "synthetic-diagnostic-session"},
        separators=(",", ":"),
    )
    try:
        result = subprocess.run(
            argv,
            input=synthetic_payload,
            capture_output=True,
            text=True,
            timeout=timeout,
            env=_clean_probe_env(workspace_root),
        )
    except FileNotFoundError:
        return {"event": event, "stage": "pre-startup", "exitCode": 127, "stderrPresent": False}
    except PermissionError:
        return {"event": event, "stage": "pre-startup", "exitCode": 126, "stderrPresent": False}
    except subprocess.TimeoutExpired:
        return {"event": event, "stage": "timeout", "exitCode": None, "stderrPresent": False}
    except OSError:
        return {"event": event, "stage": "pre-startup", "exitCode": 126, "stderrPresent": False}

    stderr_present = bool(result.stderr.strip())
    if result.returncode == 0:
        stage = "ok"
    elif result.returncode in (126, 127):
        stage = "pre-startup"
    else:
        stage = "processing"
    return {
        "event": event,
        "stage": stage,
        "exitCode": result.returncode,
        "stderrPresent": stderr_present,
    }


def _iter_event_hooks(document, event):
    hooks = document.get("hooks")
    if not isinstance(hooks, dict):
        return []
    groups = hooks.get(event)
    if not isinstance(groups, list):
        return []
    entries = []
    for group in groups:
        if not isinstance(group, dict):
            continue
        group_hooks = group.get("hooks")
        if not isinstance(group_hooks, list):
            continue
        for hook_entry in group_hooks:
            if isinstance(hook_entry, dict) and hook_entry.get("type") == "command":
                entries.append(hook_entry)
    return entries


def collect_diagnostics(*, event, workspace_root, home_dir, probe=False, timeout=5):
    workspace_path = Path(workspace_root)
    home_path = Path(home_dir)
    candidates = [
        ("repo-checked-in", workspace_path / ".claude" / "settings.json"),
        ("workspace-local", workspace_path / ".claude" / "settings.local.json"),
        ("user", home_path / ".claude" / "settings.json"),
        ("user-local", home_path / ".claude" / "settings.local.json"),
    ]
    sources = []
    matches = []
    for scope, path in candidates:
        if not path.exists():
            sources.append({"sourceScope": scope, "status": "absent"})
            continue
        try:
            raw = path.read_text(encoding="utf-8")
        except OSError:
            sources.append({"sourceScope": scope, "status": "unreadable"})
            continue
        try:
            document = json.loads(raw)
        except ValueError:
            sources.append({"sourceScope": scope, "status": "malformed"})
            continue
        if not isinstance(document, dict):
            sources.append({"sourceScope": scope, "status": "malformed"})
            continue
        sources.append({"sourceScope": scope, "status": "ok"})
        for hook_entry in _iter_event_hooks(document, event):
            owner = _classify_owner(scope, hook_entry)
            record = {"event": event, "sourceScope": scope, "owner": owner}
            if probe:
                record.update(probe_hook(hook_entry, event=event, timeout=timeout, workspace_root=workspace_path))
            matches.append(record)
    return {
        "event": event,
        "probed": bool(probe),
        "sources": sources,
        "matches": matches,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--event", required=True, help="Claude hook event name (e.g. UserPromptSubmit, PreToolUse)")
    parser.add_argument("--workspace", default=os.getcwd(), help="Workspace root directory")
    parser.add_argument("--home", default=str(Path.home()), help="User home directory")
    parser.add_argument("--probe", action="store_true", help="Run a bounded synthetic invocation for each matched hook")
    parser.add_argument("--timeout", type=int, default=5, help="Per-hook probe timeout in seconds (default: 5)")
    args = parser.parse_args()
    report = collect_diagnostics(
        event=args.event,
        workspace_root=args.workspace,
        home_dir=args.home,
        probe=args.probe,
        timeout=max(1, min(args.timeout, 15)),
    )
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
