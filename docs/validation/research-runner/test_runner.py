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
        if thread:
            return json.loads(body.splitlines()[2][6:])["item"]
        return json.loads(body)["result"]
    finally:
        writer.close()
        await writer.wait_closed()


class Peers:
    def __init__(self, fault):
        self.fault = fault
        self.tasks = []
        self.roots = []
        self.calls = []
        self.clients = []
        self.endpoints = []
        self.waiting = asyncio.Event()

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
            mcp = re.search(r'^url = "([^"]+)"', config, re.M)[1]
            self.endpoints.append(urlsplit(mcp))
            if role == "child" and self.fault == "timeout":
                await reader.read()
                return
            tid = role + "-thread"
            turn = role + "-turn"
            init = await request("initialize")
            send(id=init["id"], result=dict(userAgent="codex/0.173.0", codexHome=str(home),
                                          platformOs="macos", platformFamily="unix"))
            await request("initialized")
            read = await request("config/read")
            names = json.loads(re.search(r'^enabled_tools = (.*)$', config, re.M)[1])
            actual = dict(model="ork610-scripted", model_provider="ork610-local", approval_policy="never",
                          sandbox_mode="read-only", web_search="disabled",
                          features=dict(shell_tool=False, multi_agent_v2=False),
                          agents=dict(enabled=False),
                          model_providers={"ork610-local": dict(base_url=provider)},
                          mcp_servers=dict(ork610=dict(url=mcp, enabled_tools=names,
                              default_tools_approval_mode="prompt",
                              tools={n: dict(approval_mode="approve") for n in names})))
            if self.fault == "effective":
                actual["features"]["shell_tool"] = True
            if self.fault == "server":
                actual["mcp_servers"]["extra"] = {}
            if self.fault == "approval":
                actual["mcp_servers"]["ork610"]["default_tools_approval_mode"] = "approve"
            send(id=read["id"], result=dict(config=actual))
            start = await request("thread/start")
            send(id=start["id"], result=dict(thread=dict(id=tid), cwd=str(cwd),
                 model="ork610-scripted", modelProvider="ork610-local", approvalPolicy="never",
                 sandbox=dict(type="readOnly", networkAccess=self.fault == "network")))
            seq = 0

            async def rpc(method, **params):
                nonlocal seq
                seq += 1
                return await post(mcp, dict(jsonrpc="2.0", id=seq, method=method, params=params))

            await rpc("initialize", protocolVersion="2025-06-18")
            tools = (await rpc("tools/list"))["tools"]
            names = [t["name"] for t in tools]
            assert names == (["wait_for_run_event"] if role == "parent" else
                             ["challenge_read", "context_read", "report_submit", "receipt_read"])
            catalog = await request("mcpServerStatus/list")
            send(id=catalog["id"], result=dict(data=[dict(name="ork610", toolsError=None,
                 tools={tool["name"]: tool for tool in tools}, resources=[], resourceTemplates=[])],
                 nextCursor=None))
            req = await request("turn/start")
            prompt = req["params"]["input"][0]["text"]
            send(id=req["id"], result=dict(turn=dict(id=turn, status="inProgress")))
            send(method="turn/started", params=dict(threadId=tid, turn=dict(id=turn)))
            inputs = [dict(type="message", role=role_name, content=[dict(type="input_text", text=text)])
                      for role_name, text in [("developer", start["params"]["developerInstructions"]),
                                              ("user", prompt)]]
            if self.fault == "history":
                inputs.insert(0, dict(type="function_call", name="shell"))
            if self.fault == "user":
                send(method="item/completed", params=dict(threadId=tid, turnId=turn,
                     item=dict(type="userMessage", id="extra", content=[dict(type="text", text="other")])))
            exposed = [dict(type="function", name="mcp__ork610__" + t["name"],
                            parameters=t["inputSchema"]) for t in tools]
            if self.fault == "resource":
                exposed.append(dict(type="function", name="read_mcp_resource"))
            if self.fault == "shell":
                exposed.append(dict(type="function", name="shell"))
            while True:
                item = await post(provider + "/responses", dict(model="ork610-scripted", stream=True,
                                  tools=exposed, input=inputs), tid)
                if item["type"] == "message":
                    break
                name = item["name"].split("__")[-1]
                args = json.loads(item["arguments"])
                self.calls.append(name)
                if role == "parent":
                    self.waiting.set()
                if name == "challenge_read":
                    await self.waiting.wait()
                    if self.fault == "path":
                        args["path"] = "../other"
                    if self.fault == "swap":
                        file = cwd / "challenge.txt"
                        file.rename(cwd / "old")
                        file.write_bytes((cwd / "old").read_bytes())
                if self.fault == "stale" and name == "report_submit":
                    args["generation"] = "old"
                result = await rpc("tools/call", name=name, arguments=args)
                if self.fault == "retry" and name == "report_submit":
                    await rpc("tools/call", name=name, arguments=args)
                evidence = dict(type="mcpToolCall", server="ork610", tool=name,
                                id=item["call_id"], arguments=args, status="completed", result=result)
                if self.fault == "tool-error":
                    result["isError"] = True
                if self.fault == "turn":
                    turn = "foreign-turn"
                if self.fault == "extra-start":
                    send(method="item/started", params=dict(threadId=tid, turnId=turn,
                         item=dict(evidence, id="orphan", status="inProgress", result=None)))
                if self.fault == "call-id":
                    evidence["id"] = "unrelated"
                if self.fault != "missing":
                    send(method="item/completed", params=dict(threadId=tid, turnId=turn, item=evidence))
                text = result["content"][0]["text"]
                if self.fault == "forged" and role == "parent":
                    text = "{}"
                if self.fault == "replace":
                    inputs[0]["content"][0]["text"] = "injected"
                inputs.extend([item, dict(type="function_call_output", call_id=item["call_id"], output=text)])
            if self.fault == "foreign" and role == "parent":
                tid = "replacement"
            answer = item["content"][0]["text"]
            if self.fault == "answer" and role == "parent":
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
            if fault in ("network", "shell", "effective", "server", "approval", "resource"):
                self.assertEqual(peers.calls, [])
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
                      "tool-error", "extra-start", "user"):
            with self.subTest(fault=fault):
                await self.exercise(fault)
