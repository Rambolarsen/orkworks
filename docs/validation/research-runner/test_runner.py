"""Only simulated App Server peers. No executable lookup or subprocess."""
import asyncio
import json
from unittest.mock import patch
import re
import socket
import unittest
from urllib.parse import urlsplit

from runner import run
from endpoint import Endpoint


async def post(url, payload, thread=None):
    target = urlsplit(url)
    reader, writer = await asyncio.open_connection(target.hostname, target.port)
    try:
        data = json.dumps(payload).encode()
        headers = (f"POST {target.path} HTTP/1.1\r\nHost: {target.netloc}\r\n"
                   f"Content-Type: application/json\r\nContent-Length: {len(data)}\r\n")
        if thread:
            headers += f"Thread-Id: {thread}\r\n"
        writer.write(headers.encode() + b"\r\n" + data)
        await writer.drain()
        head, body = (await reader.read()).split(b"\r\n\r\n")
        if not head.startswith(b"HTTP/1.1 200"):
            raise ConnectionError()
        return json.loads(body.splitlines()[2][6:])["item"]
    finally:
        writer.close()
        await writer.wait_closed()


class Peers:
    def __init__(self, fault):
        self.fault = fault
        self.injected = False
        self.tasks = []
        self.roots = []
        self.calls = []
        self.clients = []
        self.endpoints = []
        self.waiting = asyncio.Event()

    def inject(self, name):
        if name != self.fault:
            return False
        self.injected = True
        return True

    async def connect(self, role, home, cwd):
        self.roots.append(home.parent)
        a, b = socket.socketpair()
        client = await asyncio.open_connection(sock=a)
        server = await asyncio.open_connection(sock=b)
        self.clients.append(client[1])
        self.tasks.append(asyncio.create_task(self.serve(role, home, cwd, *server)))
        return client

    async def serve(self, role, home, cwd, reader, writer):
        async def request(method):
            msg = json.loads(await reader.readline())
            assert msg["method"] == method
            return msg

        def send(**msg):
            writer.write(json.dumps(msg).encode() + b"\n")

        try:
            config = (home / "config.toml").read_text()
            assert 'shell_tool = false' in config and 'multi_agent_v2 = false' in config
            assert 'sandbox_mode = "read-only"' in config
            assert json.loads((home / "models.json").read_text())["models"][0]["apply_patch_tool_type"] is None
            provider = re.search(r'^base_url = "([^"]+)"', config, re.M)[1]
            assert "[mcp_servers" not in config
            self.endpoints.append(urlsplit(provider))
            if role == "child" and self.inject("timeout"):
                await reader.read()
                return
            tid = role + "-thread"
            turn = role + "-turn"
            init = await request("initialize")
            assert init["params"]["capabilities"]["experimentalApi"] is True
            send(id=init["id"], result=dict(userAgent="codex/0.173.0", codexHome=str(home),
                                          platformOs="macos", platformFamily="unix"))
            await request("initialized")
            read = await request("config/read")
            actual = dict(model="ork610-scripted", model_provider="ork610-local", approval_policy="never",
                          sandbox_mode="read-only", web_search="disabled",
                          features=dict(shell_tool=False, multi_agent_v2=False),
                          agents=dict(enabled=False),
                          model_providers={"ork610-local": dict(base_url=provider)},
                          mcp_servers={})
            if self.inject("effective"):
                actual["features"]["shell_tool"] = True
            if self.inject("server"):
                actual["mcp_servers"]["extra"] = {}
            if self.inject("approval"):
                actual["approval_policy"] = "on-request"
            send(id=read["id"], result=dict(config=actual))
            start = await request("thread/start")
            send(id=start["id"], result=dict(thread=dict(id=tid), cwd=str(cwd),
                 model="ork610-scripted", modelProvider="ork610-local", approvalPolicy="never",
                 sandbox=dict(type="readOnly", networkAccess=self.inject("network"))))
            tools = start["params"]["dynamicTools"]
            assert all(t["type"] == "function" and t["deferLoading"] is False for t in tools)
            names = [t["name"] for t in tools]
            assert names == (["wait_for_run_event"] if role == "parent" else
                             ["challenge_read", "context_read", "report_submit", "receipt_read"])
            if self.inject("legacy"):
                await post(provider[:-3] + "/mcp", dict(jsonrpc="2.0", method="initialize", id=1))
            req = await request("turn/start")
            prompt = req["params"]["input"][0]["text"]
            send(id=req["id"], result=dict(turn=dict(id=turn, status="inProgress")))
            send(method="turn/started", params=dict(threadId=tid, turn=dict(id=turn)))
            inputs = [dict(type="message", role=role_name, content=[dict(type="input_text", text=text)])
                      for role_name, text in [("developer", start["params"]["developerInstructions"]),
                                              ("user", prompt)]]
            if self.inject("history"):
                inputs.insert(0, dict(type="function_call", name="shell"))
            if self.inject("user"):
                send(method="item/completed", params=dict(threadId=tid, turnId=turn,
                     item=dict(type="userMessage", id="extra", content=[dict(type="text", text="other")])))
            exposed = [dict(type="function", name=t["name"], description=t["description"],
                            strict=False, parameters=t["inputSchema"]) for t in tools]
            if self.inject("schema"):
                exposed[0]["parameters"]["additionalProperties"] = True
            if self.inject("numeric-schema"):
                exposed[0]["parameters"]["additionalProperties"] = 0
            if self.inject("deferred"):
                exposed[0]["defer_loading"] = True
            if role == "child" and self.inject("child-extra"):
                exposed.append(dict(type="function", name="list_mcp_resources"))
            if self.inject("resource"):
                exposed.append(dict(type="function", name="read_mcp_resource"))
            if self.inject("shell"):
                exposed.append(dict(type="function", name="shell"))
            seq = 0
            while True:
                item = await post(provider + "/responses", dict(model="ork610-scripted", stream=True,
                                  tools=exposed, input=inputs), tid)
                if item["type"] == "message":
                    break
                name = item["name"]
                args = json.loads(item["arguments"])
                self.calls.append(name)
                if role == "parent":
                    self.waiting.set()
                if name == "challenge_read":
                    await self.waiting.wait()
                    if self.inject("path"):
                        args["path"] = "../other"
                    if self.inject("swap"):
                        file = cwd / "challenge.txt"
                        file.rename(cwd / "old")
                        file.write_bytes((cwd / "old").read_bytes())
                if name == "report_submit" and self.inject("stale"):
                    args["generation"] = "old"
                seq += 1
                evidence = dict(type="dynamicToolCall", namespace=None, tool=name, id=item["call_id"],
                                arguments=args, status="inProgress", contentItems=None, success=None)
                if self.inject("extra-start"):
                    send(method="item/started", params=dict(threadId=tid, turnId=turn,
                         item=dict(evidence, id="orphan")))
                if not self.inject("no-start"):
                    send(method="item/started", params=dict(threadId=tid, turnId=turn, item=evidence))
                params = dict(threadId=tid, turnId=turn, callId=item["call_id"],
                              namespace=None, tool=name, arguments=args)
                if self.inject("turn"):
                    params["turnId"] = "foreign-turn"
                if self.inject("namespace"):
                    params["namespace"] = "other"
                if self.inject("role"):
                    params["tool"] = "challenge_read"
                if self.inject("foreign-request"):
                    params["threadId"] = "other"
                if role == "child" and seq > 1 and self.inject("rpc-reuse"):
                    seq = 1
                if self.inject("request-call"):
                    params["callId"] = "other"
                method = "item/tool/call" if not self.inject("method") else "item/commandExecution/requestApproval"
                send(id=seq, method=method, params=params)
                if role == "parent" and self.inject("pending-replay"):
                    send(id=seq + 1, method=method, params=params)
                reply = json.loads(await reader.readline())
                assert reply["id"] == seq and reply["result"]["success"] is True
                if name == "report_submit" and self.inject("retry"):
                    send(id=seq + 10, method=method, params=params)
                content = reply["result"]["contentItems"]
                assert len(content) == 1 and content[0]["type"] == "inputText"
                text = content[0]["text"]
                evidence.update(status="completed", success=True, contentItems=content, durationMs=1)
                if self.inject("tool-error"):
                    evidence["success"] = False
                if self.inject("completion"):
                    evidence["contentItems"] = [dict(type="inputText", text="other")]
                if self.inject("call-id"):
                    evidence["id"] = "unrelated"
                if not self.inject("missing"):
                    send(method="item/completed", params=dict(threadId=tid, turnId=turn, item=evidence))
                if role == "parent" and self.inject("forged"):
                    text = "{}"
                if self.inject("replace"):
                    inputs[0]["content"][0]["text"] = "injected"
                output = dict(type="function_call_output", call_id=item["call_id"], output=text)
                if role == "child":
                    # 0.173.0 fills missing item IDs from its thread UUIDv7 allocator.
                    suffix = f"019a1111-2222-7333-8444-{seq:012d}"
                    item["id"] = "fc_" + suffix
                    output["id"] = "fco_" + suffix
                    if self.inject("bad-id"):
                        output["id"] = "fco_invalid"
                    if seq > 1 and self.inject("repeat-id"):
                        output["id"] = "fco_019a1111-2222-7333-8444-000000000001"
                    output["output"] = [dict(type="input_text", text=text)]
                    if self.inject("extra-text"):
                        output["output"] *= 2
                inputs.extend([item, output])
            if role == "parent" and self.inject("foreign"):
                tid = "replacement"
            answer = item["content"][0]["text"]
            if role == "parent" and self.inject("answer"):
                answer = "wrong"
            send(method="item/completed", params=dict(threadId=tid, turnId=turn,
                 item=dict(id=item["id"], type="agentMessage", text=answer)))
            send(method="turn/completed", params=dict(threadId=tid, turn=dict(id=turn, status="completed")))
            await writer.drain()
        finally:
            writer.close()
            await writer.wait_closed()


class TestRunner(unittest.IsolatedAsyncioTestCase):
    async def exercise(self, fault=None):
        peers = Peers(fault)
        try:
            result = await asyncio.wait_for(run(peers.connect), 3)
            self.assertEqual(result, "stopped" if fault else "transport-joined")
            self.assertTrue(peers.roots)
            if fault:
                self.assertTrue(peers.injected, "peer stopped before injecting fault")
            if fault == "pending-replay":
                self.assertNotIn("challenge_read", peers.calls)
            if fault in ("network", "shell", "effective", "server", "approval", "resource"):
                self.assertEqual(peers.calls, [])
            if fault == "child-extra":
                self.assertEqual(peers.calls, ["wait_for_run_event"])
            if fault == "timeout":
                self.assertTrue(peers.waiting.is_set())
            self.assertTrue(all(w.is_closing() for w in peers.clients))
            for endpoint in peers.endpoints:
                with self.assertRaises(OSError):
                    await asyncio.open_connection(endpoint.hostname, endpoint.port)
            self.assertTrue(all(not path.exists() for path in peers.roots))
            if not fault:
                self.assertEqual(peers.calls, ["wait_for_run_event", "context_read", "challenge_read",
                                               "report_submit", "receipt_read"])
        finally:
            for task in peers.tasks:
                if not task.done():
                    task.cancel()
            errors = await asyncio.gather(*peers.tasks, return_exceptions=True)
            if not fault:
                for error in errors:
                    if error:
                        raise error

    async def test_shutdown_before_handler_starts(self):
        # A task cancelled before its first step never runs its finally block.
        async with Endpoint([]) as endpoint:
            left, right = socket.socketpair()
            try:
                reader, writer = await asyncio.open_connection(sock=left)
                endpoint.accept(reader, writer)
            finally:
                right.close()
        try:
            self.assertTrue(writer.is_closing())
        finally:
            writer.close()
            await writer.wait_closed()

    async def test_join(self):
        await self.exercise()

    async def test_timeout_closes_pending_parent(self):
        with patch("runner.TIMEOUT", 1.0):
            await self.exercise("timeout")

    async def test_rejections(self):
        for fault in ("network", "shell", "path", "swap", "stale", "retry", "call-id",
                      "effective", "server", "approval", "resource", "turn",
                      "missing", "forged", "foreign", "answer", "history", "replace",
                      "tool-error", "extra-start", "user", "schema", "deferred", "child-extra",
                      "namespace", "role", "foreign-request", "rpc-reuse", "request-call", "method",
                      "completion", "no-start", "legacy", "numeric-schema", "bad-id", "repeat-id",
                      "extra-text", "pending-replay"):
            with self.subTest(fault=fault):
                await self.exercise(fault)
