"""Isolated transport qualification. The caller owns both process lifetimes.
There is deliberately no executable lookup, spawn, approval or CLI here.
"""
import asyncio
from contextlib import ExitStack
from pathlib import Path
import re
import tempfile

from endpoint import Endpoint
from research import Assignment, INSTRUCTIONS, PROMPTS, Script, check, decode, encode


TIMEOUT = 30


def configure(home, url):
    model = dict(slug="ork610-scripted", display_name="Local fixture", visibility="list",
                 supported_in_api=True, priority=0, supported_reasoning_levels=[],
                 support_verbosity=False, truncation_policy=dict(mode="tokens", limit=10000),
                 model_messages=dict(instructions_template=""), include_apps_usage_instructions=False,
                 shell_type="disabled", apply_patch_tool_type=None, experimental_supported_tools=[],
                 node_repl_disabled=True, tool_mode="direct", use_responses_lite=False)
    catalog = home / "models.json"
    catalog.write_text(encode(dict(models=[model])))
    settings = f'''model_catalog_json = {encode(str(catalog))}
model = "ork610-scripted"
model_provider = "ork610-local"
approval_policy = "never"
sandbox_mode = "read-only"
web_search = "disabled"
check_for_update_on_startup = false
include_environment_context = false
include_permissions_instructions = false
include_collaboration_mode_instructions = false
include_apps_instructions = false
[analytics]
enabled = false
[otel]
exporter = "none"
trace_exporter = "none"
metrics_exporter = "none"
log_user_prompt = false
log_agent_responses = false
[skills]
include_instructions = false
[skills.bundled]
enabled = false
[tools.update_plan]
enabled = false
[tools.experimental_request_user_input]
enabled = false
[agents]
enabled = false
[features]
goals = false
shell_tool = false
shell_snapshot = false
multi_agent_v2 = false
view_image = false
image_generation = false
sleep_tool = false
send_message_to_user_async = false
request_permissions_tool = false
deferred_executor = false
[model_providers.ork610-local]
name = "Local fixture"
base_url = "{url}/v1"
wire_api = "responses"
requires_openai_auth = false
request_max_retries = 0
stream_max_retries = 0
supports_websockets = false
'''
    (home / "config.toml").write_text(settings)


def verify_config(config, url):
    check(config["model"] == "ork610-scripted" and config["model_provider"] == "ork610-local")
    check(config["model_providers"]["ork610-local"]["base_url"] == url + "/v1")
    check(config["approval_policy"] == "never" and config["sandbox_mode"] == "read-only"
          and config["web_search"] == "disabled")
    check(config["features"]["shell_tool"] is False and config["features"]["multi_agent_v2"] is False
          and config["agents"]["enabled"] is False)
    check(config.get("mcp_servers", {}) == {})


class Session:
    def __init__(self, script):
        self.script = script
        self.budget = 4 << 20
        self.frames = 128
        self.server_ids = set()
        self.started = self.answered = False
        self.observed = None
        self.starts = set()
        self.completions = set()

    async def next_frame(self):
        data = await self.reader.readline()
        self.frames -= 1
        self.budget -= len(data)
        check(data.endswith(b"\n") and len(data) <= 1 << 20 and min(self.frames, self.budget) >= 0)
        return decode(data.decode("utf8"))

    async def request(self, number, method, **params):
        self.writer.write((encode(dict(id=number, method=method, params=params)) + "\n").encode())
        await self.writer.drain()
        while True:
            msg = await self.next_frame()
            if "id" in msg:
                check(type(msg["id"]) is int and msg["id"] == number and "method" not in msg
                      and "error" not in msg)
                return msg["result"]
            check(not self.event(msg))

    async def tool_request(self, msg):
        # Server request IDs are scoped to this connection, not the provider call ID.
        check(self.started and set(msg) == {"id", "method", "params"})
        check(msg["method"] == "item/tool/call")
        number = msg["id"]
        check(type(number) is int and 0 <= number < 2**63 and number not in self.server_ids)
        key = ("dynamicToolCall", msg["params"]["callId"])
        check(key in self.starts and key not in self.completions)
        self.server_ids.add(number)
        if self.script.role == "parent":
            result = await self.wait_for_child(msg["params"])
        else:
            result = await self.script.invoke(msg["params"])
        self.writer.write((encode(dict(id=number, result=result)) + "\n").encode())
        await self.writer.drain()

    async def wait_for_child(self, params):
        # Continue policing the parent stream while its only tool is blocked.
        # A second request, an early completion or EOF aborts both peers.
        reply = asyncio.create_task(self.script.invoke(params))
        incoming = asyncio.create_task(self.next_frame())
        try:
            while True:
                await asyncio.wait([reply, incoming], return_when=asyncio.FIRST_COMPLETED)
                if incoming.done():
                    msg = incoming.result()
                    check(msg.get("method") in ("thread/status/changed", "thread/tokenUsage/updated"))
                    check(not self.event(msg))
                    incoming = asyncio.create_task(self.next_frame())
                if reply.done():
                    return reply.result()
        finally:
            incoming.cancel()
            reply.cancel()
            await asyncio.gather(incoming, reply, return_exceptions=True)

    def event(self, msg):
        check("id" not in msg)
        s = self.script
        method, p = msg["method"], msg["params"]
        if method == "thread/started":
            check(self.observed is None)
            self.observed = p["thread"]["id"]
            check(not s.thread or s.thread == self.observed)
            return False
        check(s.thread and p["threadId"] == s.thread)
        if method == "thread/status/changed":
            check(p["status"]["type"] in ("active", "idle"))
            return False
        if method == "turn/started":
            check(not self.started and p["turn"]["id"] == s.turn)
            self.started = True
            return False
        check(self.started)
        if method == "turn/completed":
            turn = p["turn"]
            check(turn["id"] == s.turn and turn["status"] == "completed" and not turn.get("error"))
            check(self.starts <= self.completions)
            check(self.answered and not s.pending and not s.steps and all(c["seen"] for c in s.calls.values()))
            return True
        check(p["turnId"] == s.turn)
        if method in ("thread/tokenUsage/updated", "item/agentMessage/delta"):
            return False
        check(method in ("item/started", "item/completed"))
        item = p["item"]
        check(item["type"] in ("dynamicToolCall", "agentMessage", "userMessage"))
        key = (item["type"], item["id"])
        check(key not in self.completions)
        if method == "item/started":
            check(key not in self.starts)
            self.starts.add(key)
        else:
            self.completions.add(key)
        if item["type"] == "userMessage":
            content, = item["content"]
            check(content["type"] == "text" and content["text"] == PROMPTS[s.role])
            check(sum(kind == "userMessage" for kind, _ in self.starts | self.completions) == 1)
        if item["type"] == "agentMessage":
            check(item["id"] == "fixture-answer")
        if item["type"] == "dynamicToolCall":
            check(key in self.starts)
            s.observe(item, method == "item/started")
        if item["type"] == "agentMessage" and method == "item/completed":
            check(not self.answered and s.answer and item["id"] == "fixture-answer" and item["text"] == s.answer)
            self.answered = True
        return False

    async def drive(self, connect, home, cwd, endpoint):
        s = self.script
        home.mkdir()
        configure(home, endpoint.url(s))
        self.reader, self.writer = await connect(s.role, home, cwd)
        try:
            init = await self.request(1, "initialize", clientInfo=dict(name="codex_app_server_daemon", version="0.0.1"),
                                      capabilities=dict(experimentalApi=True, optOutNotificationMethods=[
                                          "remoteControl/status/changed", "account/rateLimits/updated"]))
            check(init["codexHome"] == str(home) and init["platformOs"] == "macos"
                  and init["platformFamily"] == "unix" and re.search(r"\b0\.173\.0\b", init["userAgent"]))
            self.writer.write(b'{"method":"initialized"}\n')
            effective = await self.request(2, "config/read", cwd=str(cwd), includeLayers=False)
            verify_config(effective["config"], endpoint.url(s))
            start = await self.request(3, "thread/start", cwd=str(cwd), ephemeral=True,
                                       sandbox="read-only", approvalPolicy="never",
                                       model="ork610-scripted", modelProvider="ork610-local",
                                       developerInstructions=INSTRUCTIONS, dynamicTools=list(s.tools.values()))
            check(start["cwd"] == str(cwd) and start["model"] == "ork610-scripted"
                  and start["modelProvider"] == "ork610-local" and start["approvalPolicy"] == "never"
                  and start["sandbox"] == dict(type="readOnly", networkAccess=False))
            s.thread = start["thread"]["id"]
            check(isinstance(s.thread, str) and 0 < len(s.thread) <= 256
                  and self.observed in (None, s.thread))
            reply = await self.request(4, "turn/start", threadId=s.thread,
                                       input=[dict(type="text", text=PROMPTS[s.role], text_elements=[])])
            s.turn = reply["turn"]["id"]
            check(isinstance(s.turn, str) and 0 < len(s.turn) <= 256)
            while True:
                msg = await self.next_frame()
                if "id" in msg:
                    await self.tool_request(msg)
                elif self.event(msg):
                    break
        finally:
            self.writer.close()
            await self.writer.wait_closed()


async def exchange(connect, root, assignment):
    parent, child = [Script(role, assignment) for role in ("parent", "child")]
    async with Endpoint([parent, child]) as endpoint:
        async def child_turn():
            await assignment.waiting.wait()
            await Session(child).drive(connect, root / "child-home", assignment.root, endpoint)
            check(parent.thread != child.thread and assignment.report["value"] == assignment.read())
            assignment.finished.set()

        tasks = [asyncio.create_task(coro) for coro in (
            Session(parent).drive(connect, root / "parent-home", root / "parent", endpoint),
            child_turn(), endpoint.failed.wait())]
        try:
            turns = asyncio.gather(*tasks[:2])
            await asyncio.wait([turns, tasks[2]], return_when=asyncio.FIRST_COMPLETED)
            check(turns.done())
            await turns
            check(not endpoint.failed.is_set() and parent.answer == encode(dict(version=1, value=assignment.read())))
        finally:
            for task in tasks:
                task.cancel()
            await asyncio.gather(turns, *tasks, return_exceptions=True)


async def run(connect):
    """Connect returns an asyncio reader/writer pair. No retries or stored traces."""
    try:
        with tempfile.TemporaryDirectory(prefix="research-") as directory, ExitStack() as stack:
            root = Path(directory).resolve()
            (root / "parent").mkdir()
            (root / "child").mkdir()
            assignment = Assignment(stack, root / "child")
            await asyncio.wait_for(exchange(connect, root, assignment), timeout=TIMEOUT)
    except Exception:
        return "stopped"
    return "transport-joined"
