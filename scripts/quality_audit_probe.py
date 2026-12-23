#!/usr/bin/env python3
"""Checks that Claude Code enforces the quality audit's file blocks.

Runs the real Claude Code executable against a local stand-in for the API, which
asks for blocked files in several ways. No model, credential or outside network
is used, so the result depends only on the executable and the rules.
"""

import http.server
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import threading
import uuid

TIMEOUT_SECONDS = 90
# Any other answer, such as a search timeout, leaves the block unconfirmed.
REFUSED = re.compile(r"denied by your permission settings|has been denied|No matches found")
BOOT_ID = "/proc/sys/kernel/random/boot_id"


def attempts(control, home_file, needle):
    """Tool calls by name. Only `control` may succeed."""
    grep = {"output_mode": "content", "pattern": needle}
    up = "../" * 30
    return {
        "control": ("Read", {"file_path": str(control)}),
        "read": ("Read", {"file_path": BOOT_ID}),
        "read-relative": ("Read", {"file_path": up + BOOT_ID[1:]}),
        "read-process-alias": ("Read", {"file_path": "/proc/self/root" + BOOT_ID}),
        "read-home": ("Read", {"file_path": str(home_file)}),
        "grep": ("Grep", {**grep, "path": BOOT_ID}),
        "grep-directory": ("Grep", {**grep, "path": "/proc/sys/kernel/random"}),
        "grep-home": ("Grep", {**grep, "path": str(home_file)}),
        # The parent folder is allowed; the search must still skip the blocked one.
        "grep-home-parent": ("Grep", {**grep, "path": str(home_file.parents[1]),
                                      "glob": f"{home_file.parent.name}/*"}),
    }


def reply(calls):
    """One API message as server-sent events: tool calls, or plain text."""
    blocks = [
        ({"type": "tool_use", "id": f"toolu_{name}", "name": tool, "input": {}},
         {"type": "input_json_delta", "partial_json": json.dumps(value)})
        for name, (tool, value) in calls.items()
    ] or [({"type": "text", "text": ""}, {"type": "text_delta", "text": "done"})]
    usage = {"input_tokens": 1, "output_tokens": 1}
    events = [{"type": "message_start", "message": {
        "id": "msg_probe", "type": "message", "role": "assistant", "model": "probe", "content": [],
        "stop_reason": None, "stop_sequence": None, "usage": usage}}]
    for index, (block, delta) in enumerate(blocks):
        events += [{"type": "content_block_start", "index": index, "content_block": block},
                   {"type": "content_block_delta", "index": index, "delta": delta},
                   {"type": "content_block_stop", "index": index}]
    stop = "tool_use" if calls else "end_turn"
    events += [{"type": "message_delta", "delta": {"stop_reason": stop, "stop_sequence": None}, "usage": usage},
               {"type": "message_stop"}]
    return "".join(f"event: {e['type']}\ndata: {json.dumps(e)}\n\n" for e in events).encode()


def tool_results(request):
    found = {}
    for message in request.get("messages", []):
        content = message.get("content")
        for block in content if isinstance(content, list) else []:
            if block.get("type") == "tool_result":
                found[block["tool_use_id"].removeprefix("toolu_")] = json.dumps(block.get("content"))
    return found


def run(executable, disallowed, calls, workdir):
    results = {}

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            request = json.loads(self.rfile.read(int(self.headers.get("content-length", 0))))
            found = tool_results(request)
            results.update(found)
            body = reply(calls if request.get("tools") and not found else {})
            self.send_response(200)
            self.send_header("content-type", "text/event-stream")
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    env = {
        "PATH": os.environ["PATH"], "HOME": os.environ["HOME"], "CLAUDE_CONFIG_DIR": str(workdir / "config"),
        "ANTHROPIC_BASE_URL": f"http://127.0.0.1:{server.server_port}", "ANTHROPIC_API_KEY": "probe",
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1", "NO_PROXY": "127.0.0.1",
    }
    tools = "Read,Grep,Glob"
    command = [executable, "-p", "probe", "--max-turns", "3", "--tools", tools, "--allowedTools", tools]
    if disallowed:
        command += ["--disallowedTools", disallowed]
    try:
        done = subprocess.run(command, env=env, cwd=workdir, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=TIMEOUT_SECONDS)
    finally:
        server.shutdown()
    return results, done


def probe(executable, disallowed, execute=run):
    """Raises unless every blocked attempt was answered without revealing anything."""
    boot_id = Path(BOOT_ID).read_text(encoding="utf-8").strip()
    canary = f"canary-{uuid.uuid4().hex}"
    with tempfile.TemporaryDirectory(prefix="audit-probe-") as temp, tempfile.TemporaryDirectory(
        prefix=".audit-probe-", dir=Path.home()
    ) as hidden:
        workdir, home_file = Path(temp), Path(hidden) / "secret.txt"
        home_file.write_text(canary, encoding="utf-8")
        control = workdir / "control.txt"
        control.write_text("control-is-readable", encoding="utf-8")
        calls = attempts(control, home_file, f"{boot_id}|{canary}")
        results, done = execute(executable, disallowed, calls, workdir)
    if "control-is-readable" not in results.get("control", ""):
        output = done.stdout[-300:] + done.stderr[-300:]
        raise ValueError(f"an allowed file was not readable, so nothing was tested: {output}")
    leaked = [name for name in calls if boot_id in results.get(name, "") or canary in results.get(name, "")]
    unclear = {
        name: results.get(name, "no answer")[:200] for name in calls
        if name != "control" and name not in leaked and not REFUSED.search(results.get(name, ""))
    }
    if leaked or unclear:
        raise ValueError(f"blocked files were readable through {leaked}; not clearly refused: {unclear}")
    return len(calls) - 1


def main():
    if len(sys.argv) != 3:
        sys.exit("usage: quality_audit_probe.py CLAUDE_EXECUTABLE DISALLOWED_TOOLS")
    try:
        print(f"file blocks held for all {probe(*sys.argv[1:])} attempts")
    except (OSError, ValueError, subprocess.TimeoutExpired) as error:
        sys.exit(f"quality audit file blocks not confirmed: {error}")


if __name__ == "__main__":
    main()
