"""Exercise Freehand's fixed shell edit in a disposable network-disabled guest."""
import json
import os
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).parent))

from edit_fixture import APPROVED, MODEL, PROMPT, REPLY, TOOL_ARGS, EditFailure, guard_tool, init_repo, status, verify_edit

WORK = Path("/pilot/work")
PREVIEW_RECEIPT = Path("/pilot/preview-ready")
BLOCKED_ENV = {"OPENAI_API_KEY", "ANTHROPIC_API_KEY", "SSH_AUTH_SOCK", "GITHUB_TOKEN", "GH_TOKEN",
               "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"}


def isolation():
    engine_mounts = {"/", "/dev", "/dev/shm", "/dev/mqueue", "/dev/pts", "/etc/passwd",
                     "/etc/group", "/etc/hostname", "/run", "/run/.containerenv", "/run/secrets",
                     "/pilot", "/tmp", "/var/tmp", "/proc", "/sys"}
    locations = {line.split()[4] for line in Path("/proc/self/mountinfo").read_text().splitlines()}
    extra_mounts = {point for point in locations - engine_mounts
                    if not point.startswith(("/dev/", "/proc/", "/sys/"))}
    secrets = Path("/run/secrets")

    interfaces = {interface.name for interface in Path("/sys/class/net").iterdir()}
    if (interfaces != {"lo"} or os.getuid() != 65532 or extra_mounts or (secrets.exists() and any(secrets.iterdir()))
            or any(key.startswith("ORKWORKS_") for key in os.environ) or BLOCKED_ENV & os.environ.keys()
            or Path("/pilot/freehand/auth.json").exists()):
        raise EditFailure("The edit guest failed its isolation check")


def request_edit(body):
    from fakes import call

    items = [item for item in body["input"] if item.get("role") == "user"]
    parts = items[0].get("content") if len(items) == 1 else []
    tools = [tool.get("name") for tool in body.get("tools", [])]
    if (status(WORK) or body.get("model") != MODEL or tools != ["bash"] or len(parts) != 1
            or parts[0].get("type") != "input_text" or not parts[0].get("text", "").endswith(PROMPT)):
        raise EditFailure("The first fixture request was unexpected")
    return [call("bash", 1, **TOOL_ARGS)]


def verify_and_reply(body, preview):
    from fakes import say

    results = [item for item in body["input"] if item.get("type") == "function_call_output"]
    if len(results) != 1 or results[0].get("call_id") != "call_bash_1" or not results[0]["output"].startswith("[exit 0, "):
        raise EditFailure("The fixture did not receive a successful bash result")
    verify_edit(WORK)
    print("OW-PILOT exact single-file Git diff verified", flush=True)
    if preview:
        with PREVIEW_RECEIPT.open("x", encoding="ascii") as stream:
            stream.write(preview)
        print("Fixture test passed. Request the preview while this session is open.", flush=True)
    return [say(REPLY)]


def probe_components():
    from freehand import session
    from freehand.runtime.agent import Agent

    agent = Agent(session.create(WORK, interactive=True))
    agent.start()
    agent.items = [agent.provider.user([{"type": "input_text", "text": PROMPT}])]
    token, kind = agent.credentials()
    if token is not None or kind != "none":
        raise EditFailure("The fixture provider received unexpected credentials")
    first = agent.provider.send(agent, token, kind)
    new, calls, _ = agent.provider.digest(first)
    if [tool["name"] for tool in calls] != ["bash"]:
        raise EditFailure("Expected one Freehand bash tool call")
    args = json.loads(calls[0]["arguments"])
    result = agent.tool_bash(args, 1)
    agent.items.extend(new + [agent.provider.tool_result(calls[0]["call_id"], result)])
    final = agent.provider.send(agent, token, kind)
    _, calls, text = agent.provider.digest(final)
    if final["status"] != "completed" or calls or text != REPLY:
        raise EditFailure("The fixture reply did not reach Freehand's provider")


def main():
    mode, *run = sys.argv[1:]
    isolation()
    if mode in {"preview", "export"} and len(run) == 1:
        preview, = run
    elif mode in {"components", "interactive"} and not run:
        preview = None
    else:
        raise EditFailure("Unknown guest scenario")

    if mode == "export":
        try:
            with PREVIEW_RECEIPT.open(encoding="ascii") as stream:
                ready = stream.read(len(preview) + 1)
        except FileNotFoundError:
            raise EditFailure("The fixture check has not passed.") from None
        if ready != preview:
            raise EditFailure("The preview belongs to a different session.")
        verify_edit(WORK)
        print(json.dumps({"run": preview, "replacement": APPROVED.decode("ascii")}))
        return

    sys.path.extend(("/opt/freehand/src", "/opt/freehand/tests"))
    from fakes import FakeResponses
    from freehand import cli, session, ui
    from freehand.runtime.agent import Agent

    init_repo(WORK)
    os.chdir(WORK)
    session.set_trust(WORK, False)
    ui.WARM = False
    Agent.tool_bash = guard_tool(WORK, Agent.tool_bash)
    server = FakeResponses([request_edit, lambda body: verify_and_reply(body, preview)])
    try:
        settings = {"api_base": server.url, "model": MODEL, "auth": "none", "session_titles": "off",
                    "model_catalog_url": "", "progress_updates": False, "compaction": {"enabled": False},
                    "request_max_retries": 0, "stream_max_retries": 0, "unbounded_connection_retries": False}
        for name, value in settings.items():
            session.save_setting(name, value)
        print("OW-PILOT guest ready", flush=True)
        if mode == "components":
            probe_components()
            if len(server.requests) != 2:
                raise EditFailure("Unexpected number of fixture requests")
            isolation()
            print("Offline Freehand fixture passed. OpenAI model requests: 0.", flush=True)
        elif mode in {"interactive", "preview"}:
            if not sys.stdin.isatty() or not sys.stdout.isatty():
                raise EditFailure("The desktop guest needs an attached PTY")
            sys.argv[1:] = ["--model", MODEL]
            if cli.main() != 0:
                raise EditFailure("Freehand exited with an error")
            verify_edit(WORK)
        else:
            raise EditFailure("Unknown guest scenario")
    finally:
        server.close()


if __name__ == "__main__":
    try:
        main()
    except EditFailure as failure:
        print(f"PILOT TEST FAILURE {failure}", file=sys.stderr, flush=True)
        raise SystemExit(1)
