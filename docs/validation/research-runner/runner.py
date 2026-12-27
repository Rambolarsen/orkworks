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


def fresh_thread(thread, cwd):
    key = thread["id"]
    check(isinstance(key, str) and 0 < len(key) <= 256 and thread["sessionId"] == key)
    check(thread["ephemeral"] is True and thread["cwd"] == str(cwd)
          and thread["modelProvider"] == "ork610-local" and thread["cliVersion"] == "0.173.0")
    check(thread["model"] == "ork610-scripted" and thread["status"]["type"] == "idle")
    check(thread["preview"] == "" and thread["turns"] == []
          and all(thread.get(name) is None for name in
                  ("path", "projectId", "attachedToThreadId", "parentThreadId", "forkedFromId")))
    return key


class Session:
    def __init__(self, script):
        self.script = script
        self.budget = 4 << 20
        self.frames = 128
        self.server_ids = set()
        self.started = self.answered = False
        self.delta = ""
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

    def bind_turn(self, turn, status):
        # The server can publish turn/started while it is still preparing the
        # turn/start reply. Whichever arrives first binds both messages.
        s = self.script
        key = turn["id"]
        check(isinstance(key, str) and 0 < len(key) <= 256 and s.turn in (None, key))
        check(turn["status"] == status and turn.get("error") is None
              and turn.get("rootTurnId") in (None, key))
        if turn["items"] != []:
            check(status == "completed" and self.answered)
            item, = turn["items"]
            check(item["type"] == "agentMessage" and item["id"] == "fixture-answer"
                  and item["text"] == s.answer)
        s.turn = key

    def event(self, msg):
        check("id" not in msg)
        s = self.script
        method, p = msg["method"], msg["params"]
        if method == "thread/started":
            check(self.observed is None and not self.started)
            self.observed = fresh_thread(p["thread"], self.cwd)
            check(not s.thread or s.thread == self.observed)
            return False
        check(s.thread and p["threadId"] == s.thread)
        if method == "thread/status/changed":
            check(p["status"]["type"] in ("active", "idle"))
            return False
        if method == "turn/started":
            check(not self.started)
            self.bind_turn(p["turn"], "inProgress")
            self.started = True
            return False
        check(self.started)
        if method == "turn/completed":
            self.bind_turn(p["turn"], "completed")
            check(self.starts <= self.completions)
            check(self.answered and not s.pending and not s.steps and all(c["seen"] for c in s.calls.values()))
            return True
        check(p["turnId"] == s.turn)
        if method == "thread/tokenUsage/updated":
            return False
        if method == "item/agentMessage/delta":
            check(("agentMessage", "fixture-answer") in self.starts and not self.answered
                  and p["itemId"] == "fixture-answer" and s.answer)
            self.delta += p["delta"]
            check(s.answer.startswith(self.delta))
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
            check(item["id"] == "fixture-answer" and s.answer
                  and item.get("phase") in (None, "final_answer") and item["text"] in ("", s.answer))
            if method == "item/completed":
                check(not self.answered and item["text"] == s.answer and self.delta in ("", s.answer))
                self.answered = True
        if item["type"] == "dynamicToolCall":
            check(key in self.starts)
            s.observe(item, method == "item/started")
        return False

    async def drive(self, connect, root, cwd, endpoint, *, parent_thread=None):
        s = self.script
        self.cwd = cwd
        # The 0.173.0 release skips creating helper symlinks in a temporary
        # Codex home. Keep the two roles' temporary trees completely separate.
        temp = root / (s.role + "-tmp")
        temp.mkdir(mode=0o700)
        home = temp / "codex"
        home.mkdir(mode=0o700)
        configure(home, endpoint.url(s))
        self.reader, self.writer = await connect(s.role, home, cwd)
        try:
            init = await self.request(1, "initialize", clientInfo=dict(name="codex_app_server_daemon", version="0.0.1"),
                                      capabilities=dict(experimentalApi=True, optOutNotificationMethods=[
                                          "remoteControl/status/changed", "account/rateLimits/updated"]))
            check(init["codexHome"] == str(home) and init["platformOs"] == "macos"
                  and init["platformFamily"] == "unix" and re.search(r"\b0\.173\.0\b", init["userAgent"]))
            s.assignment.advance(s.role + "-initialized")
            self.writer.write(b'{"method":"initialized"}\n')
            effective = await self.request(2, "config/read", cwd=str(cwd), includeLayers=False)
            verify_config(effective["config"], endpoint.url(s))
            s.assignment.advance(s.role + "-configured")
            start = await self.request(3, "thread/start", cwd=str(cwd), ephemeral=True,
                                       sandbox="read-only", approvalPolicy="never",
                                       model="ork610-scripted", modelProvider="ork610-local",
                                       developerInstructions=INSTRUCTIONS, dynamicTools=list(s.tools.values()))
            check(start["cwd"] == str(cwd) and start["model"] == "ork610-scripted"
                  and start["modelProvider"] == "ork610-local" and start["approvalPolicy"] == "never"
                  and start["sandbox"] == dict(type="readOnly", networkAccess=False)
                  and start["sandbox"]["networkAccess"] is False)
            s.thread = fresh_thread(start["thread"], cwd)
            check(self.observed in (None, s.thread) and s.thread != parent_thread)
            s.assignment.advance(s.role + "-thread")
            reply = await self.request(4, "turn/start", threadId=s.thread,
                                       input=[dict(type="text", text=PROMPTS[s.role], text_elements=[])])
            self.bind_turn(reply["turn"], "inProgress")
            s.assignment.advance(s.role + "-turn")
            while True:
                msg = await self.next_frame()
                if "id" in msg:
                    await self.tool_request(msg)
                elif self.event(msg):
                    break
        finally:
            self.writer.close()
            await self.writer.wait_closed()
        # Closing stdin finishes this one-turn peer. Require a clean stdout
        # boundary before releasing the child event or accepting the parent.
        check(await self.reader.read(1) == b"")


async def exchange(connect, root, assignment):
    parent, child = [Script(role, assignment) for role in ("parent", "child")]
    async with Endpoint([parent, child]) as endpoint:
        async def child_turn():
            await assignment.waiting.wait()
            await Session(child).drive(connect, root, assignment.root, endpoint, parent_thread=parent.thread)
            check(assignment.report["value"] == assignment.read())
            assignment.advance("child-completed")
            assignment.finished.set()

        tasks = [asyncio.create_task(coro) for coro in (
            Session(parent).drive(connect, root, root / "parent", endpoint),
            child_turn(), endpoint.failed.wait())]
        try:
            turns = asyncio.gather(*tasks[:2])
            await asyncio.wait([turns, tasks[2]], return_when=asyncio.FIRST_COMPLETED)
            check(turns.done())
            await turns
            check(not endpoint.failed.is_set() and parent.answer == encode(dict(version=1, value=assignment.read())))
            assignment.advance("parent-completed")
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
