#!/usr/bin/env -S python3 -I
"""Structural Claude observations only. Never return a hook decision."""
import hashlib
import http.client
import json
import os
import re
import sys

LIMIT = 256 * 1024
MARKER = "orkworks:harness-integration:v2:claude-code"


def unique(pairs):
    result = dict(pairs)
    if len(pairs) != len(result):
        raise ValueError()
    return result


def identifier(value):
    return isinstance(value, str) and re.fullmatch(r"[A-Za-z0-9_-]{1,128}", value)


def registry(tasks):
    if not isinstance(tasks, list) or len(tasks) > 256:
        return "unknown"
    ids = set()
    for task in tasks:
        if (not isinstance(task, dict) or not identifier(task.get("id"))
                or task["id"] in ids or task.get("status") != "running"
                or task.get("type") not in ("shell", "subagent")):
            return "unknown"
        ids.add(task["id"])
    return "busy" if ids else "empty"


def observation(event, data):
    if data.get("hook_event_name") != event:
        return None
    result = {"kind": event}
    if event == "Stop":
        if "agent_id" in data or "agent_type" in data:
            return None
    elif event in ("SubagentStart", "SubagentStop"):
        agent = data.get("agent_id")
        kind = data.get("agent_type")
        if not identifier(agent) or not isinstance(kind, str) or not kind.strip():
            return None
        result["agent"] = hashlib.sha256(agent.encode()).hexdigest()
    else:
        return None
    if event != "SubagentStart":
        continuing = data.get("stop_hook_active")
        if not isinstance(continuing, bool) or (continuing and event != "Stop"):
            return None
        tasks = registry(data.get("background_tasks"))
        # Recheck the foreground after a continuation, but never certify an empty parent.
        result["tasks"] = "unknown" if continuing and tasks == "empty" else tasks
    return result


def report():
    if len(sys.argv) != 5 or sys.argv[1:4] != ["--marker", MARKER, "--event"]:
        return
    sid = os.environ["ORKWORKS_SESSION_ID"]
    token = os.environ["ORKWORKS_REPORT_TOKEN"]
    generation = os.environ["ORKWORKS_PROMPT_HOOK_GENERATION"]
    port = int(os.environ["ORKWORKS_PORT"])
    if not (identifier(sid) and token and generation and 0 < port <= 65535):
        return
    raw = sys.stdin.buffer.read(LIMIT + 1)
    if len(raw) > LIMIT:
        return
    data = json.loads(raw, object_pairs_hook=unique)
    native = data.get("session_id")
    event = observation(sys.argv[4], data)
    if not identifier(native) or event is None:
        return
    body = dict(harnessSessionId=native, source="claude_jobs",
                confidence=0.98, promptHookGeneration=generation, claudeJobs=event)
    prompt = data.get("prompt_id")
    if isinstance(prompt, str) and re.fullmatch(
            r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}", prompt):
        material = f"orkworks:claude-prompt:v1\0{generation}\0{prompt.lower()}"
        body["claudePromptDigest"] = hashlib.sha256(material.encode()).hexdigest()
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=1)
    try:
        client.request("POST", f"/sessions/{sid}/harness-session", json.dumps(body), {
            "Authorization": "Bearer " + token, "Content-Type": "application/json"})
        client.getresponse().close()
    finally:
        client.close()


if __name__ == "__main__":
    try:
        report()
    except Exception:
        # Fail quietly on malformed or unavailable input, including transport errors.
        pass
