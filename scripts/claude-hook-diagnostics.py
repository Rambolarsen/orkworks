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
import signal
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
    shell = hook_entry.get("shell")
    if isinstance(shell, str) and shell.strip().lower() in ("bash", "/bin/bash"):
        return ["bash", "-c", command]
    return ["/bin/sh", "-c", command]


def _missing_script_for_shell(argv, workspace_root=None):
    if len(argv) < 2:
        return False
    program_name = Path(argv[0]).name.lower()
    if program_name not in SHELL_NAMES:
        return False
    if program_name in ("pwsh", "powershell", "powershell.exe"):
        for index, token in enumerate(argv[1:], start=1):
            lower = token.lower()
            if lower in ("-command", "-encodedcommand", "-c"):
                return False
            if lower == "-file":
                if index + 1 >= len(argv):
                    return True
                script_token = argv[index + 1]
                if script_token == "-" or "$" in script_token or "%" in script_token:
                    return False
                candidate = Path(script_token)
                if not candidate.is_absolute() and workspace_root is not None:
                    candidate = Path(workspace_root) / candidate
                return not candidate.exists()
        return False
    i = 1
    while i < len(argv):
        token = argv[i]
        if token in ("-c", "-s"):
            return False
        if token == "--":
            i += 1
            break
        if token in ("-o", "+o", "-O", "+O", "--rcfile", "--init-file"):
            i += 2
            continue
        if token.startswith(("-", "+")):
            i += 1
            continue
        break
    if i >= len(argv):
        return False
    token = argv[i]
    if "$" in token or "%" in token:
        return False
    candidate = Path(token)
    if not candidate.is_absolute() and workspace_root is not None:
        candidate = Path(workspace_root) / candidate
    return not candidate.exists()


def _terminate_process_group(proc):
    if os.name == "posix":
        try:
            os.killpg(proc.pid, signal.SIGKILL)
            return
        except ProcessLookupError:
            return
        except OSError:
            pass
    try:
        proc.kill()
    except OSError:
        pass


def probe_hook(hook_entry, *, event, timeout=5, workspace_root=None):
    resolved_workspace = Path(workspace_root).resolve() if workspace_root is not None else None
    argv = _build_argv(hook_entry)
    if not argv:
        return {"event": event, "stage": "pre-startup", "exitCode": 127, "stderrPresent": False}
    if _missing_script_for_shell(argv, resolved_workspace):
        return {"event": event, "stage": "pre-startup", "exitCode": 127, "stderrPresent": False}

    synthetic_payload = json.dumps(
        {"hook_event_name": event, "session_id": "synthetic-diagnostic-session"},
        separators=(",", ":"),
    ).encode("utf-8")
    cwd = str(resolved_workspace) if resolved_workspace is not None else None
    popen_kwargs = {
        "stdin": subprocess.PIPE,
        "stdout": subprocess.PIPE,
        "stderr": subprocess.PIPE,
        "env": _clean_probe_env(resolved_workspace),
        "cwd": cwd,
    }
    if os.name == "posix":
        popen_kwargs["start_new_session"] = True
    try:
        proc = subprocess.Popen(argv, **popen_kwargs)
    except FileNotFoundError:
        return {"event": event, "stage": "pre-startup", "exitCode": 127, "stderrPresent": False}
    except PermissionError:
        return {"event": event, "stage": "pre-startup", "exitCode": 126, "stderrPresent": False}
    except OSError:
        return {"event": event, "stage": "pre-startup", "exitCode": 126, "stderrPresent": False}

    try:
        _stdout_bytes, stderr_bytes = proc.communicate(input=synthetic_payload, timeout=timeout)
    except subprocess.TimeoutExpired as exc:
        stderr_chunks = [exc.stderr if isinstance(exc.stderr, bytes) else b""]
        _terminate_process_group(proc)
        try:
            _tail_out, tail_err = proc.communicate(timeout=2)
            if isinstance(tail_err, bytes):
                stderr_chunks.append(tail_err)
        except Exception:
            pass
        stderr_present = bool(b"".join(stderr_chunks).strip())
        return {"event": event, "stage": "timeout", "exitCode": None, "stderrPresent": stderr_present}

    stderr_present = bool((stderr_bytes or b"").strip())
    if proc.returncode == 0:
        stage = "ok"
    elif proc.returncode in (126, 127):
        stage = "pre-startup"
    else:
        stage = "processing"
    return {
        "event": event,
        "stage": stage,
        "exitCode": proc.returncode,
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
        except UnicodeDecodeError:
            sources.append({"sourceScope": scope, "status": "malformed"})
            continue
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
