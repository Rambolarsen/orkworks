"""Only simulated App Server peers. No executable lookup or subprocess."""
import asyncio
import json
from pathlib import Path
from unittest.mock import patch
import re
import secrets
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
    def __init__(self, fault, *, notify_first=False):
        self.fault = fault
        self.notify_first = notify_first
        self.injected = False
        self.tasks = []
        self.roots = []
        self.calls = []
        self.clients = []
        self.endpoints = []
        self.waiting = asyncio.Event()
        self.report = self.replay = self.parent_result = None
        self.event_delivered = False
        self.receipts = {}
        self.prompts = []

    def inject(self, name):
        if name != self.fault:
            return False
        self.injected = True
        return True

    async def connect(self, role, home, cwd):
        self.roots.append(cwd.parent)
        assert home == cwd.parent / (role + "-tmp") / "codex"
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
            if role == "child" and self.inject("same-thread"):
                tid = "parent-thread"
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
            thread = dict(id=tid, sessionId=tid, cliVersion="0.173.0", modelProvider="ork610-local",
                          model="ork610-scripted", path=None, projectId=None,
                          cwd=str(cwd), ephemeral=True, preview="", turns=[], parentThreadId=None,
                          forkedFromId=None, status=dict(type="idle"))
            if self.inject("saved-thread"):
                thread["path"] = "unexpected-rollout"
            if self.inject("active-thread"):
                thread["status"] = dict(type="active", activeFlags=[])
            if self.inject("thread-model"):
                thread["model"] = "other"
            if self.inject("foreign-project"):
                thread["projectId"] = "other"
            if self.inject("attached"):
                thread["attachedToThreadId"] = "other"
            if self.inject("prior-turn"):
                thread["turns"] = [{"id": "other"}]
            if self.inject("parent-thread"):
                thread["parentThreadId"] = "other"
            if self.inject("persistent"):
                thread["ephemeral"] = False
            if self.inject("wrong-root"):
                thread["cwd"] = str(cwd.parent)
            if self.inject("thread-provider"):
                thread["modelProvider"] = "other"
            if self.inject("thread-version"):
                thread["cliVersion"] = "0.180.0"
            if self.inject("session-id"):
                thread["sessionId"] = "prior"
            if self.notify_first:
                send(method="thread/started", params=dict(thread=thread))
            network = 0 if self.inject("numeric-network") else self.inject("network")
            send(id=start["id"], result=dict(thread=thread, cwd=str(cwd),
                 model="ork610-scripted", modelProvider="ork610-local", approvalPolicy="never",
                 sandbox=dict(type="readOnly", networkAccess=network)))
            tools = start["params"]["dynamicTools"]
            assert all(t["type"] == "function" and t["deferLoading"] is False for t in tools)
            names = [t["name"] for t in tools]
            assert names == (["wait_for_run_event"] if role == "parent" else
                             ["challenge_read", "context_read", "report_submit", "receipt_read"])
            if self.inject("legacy"):
                await post(provider[:-3] + "/mcp", dict(jsonrpc="2.0", method="initialize", id=1))
            req = await request("turn/start")
            prompt = req["params"]["input"][0]["text"]
            self.prompts.extend((start["params"]["developerInstructions"], prompt))
            opening = dict(id=turn, status="inProgress", rootTurnId=turn, items=[], error=None)
            notification = dict(method="turn/started", params=dict(threadId=tid, turn=opening))
            if self.notify_first:
                send(**notification)
            reply = opening.copy()
            if self.inject("turn-status"):
                reply["status"] = "failed"
            if self.inject("turn-root"):
                reply["rootTurnId"] = "other"
            if self.inject("turn-mismatch"):
                reply["id"] = reply["rootTurnId"] = "other"
            send(id=req["id"], result=dict(turn=reply))
            if not self.notify_first:
                send(**notification)
            inputs = [dict(type="message", role=role_name, content=[dict(type="input_text", text=text)])
                      for role_name, text in [("developer", start["params"]["developerInstructions"]),
                                              ("user", prompt)]]
            inputs[0]["id"] = "msg_019a1111-2222-7333-8444-000000000001"
            inputs[1]["id"] = "msg_input_019a1111-2222-4333-8444-000000000002"
            if self.inject("repeated-message-id"):
                inputs[1]["id"] = inputs[0]["id"]
            if self.inject("wrong-message-role"):
                inputs[0]["id"] = "msg_input_019a1111-2222-4333-8444-000000000003"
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
                if name == "report_submit":
                    self.report = args.copy()
                    if self.inject("previous-report"):
                        args = self.replay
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
                if name == "wait_for_run_event":
                    self.event_delivered = True
                if name == "report_submit" and self.inject("retry"):
                    send(id=seq + 10, method=method, params=params)
                content = reply["result"]["contentItems"]
                assert len(content) == 1 and content[0]["type"] == "inputText"
                text = content[0]["text"]
                evidence.update(status="completed", success=True, contentItems=content, durationMs=1)
                if name in ("report_submit", "receipt_read"):
                    self.receipts[name] = text
                    if self.inject("stale-completion-" + name):
                        evidence["contentItems"] = [dict(type="inputText", text=self.replay)]
                    if self.inject("stale-output-" + name):
                        text = self.replay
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
            if role == "parent":
                self.parent_result = json.loads(answer)
            if role == "parent" and self.inject("answer"):
                answer = "wrong"
            message = dict(id=item["id"], type="agentMessage", text=answer)
            if role == "parent":
                send(method="item/started", params=dict(threadId=tid, turnId=turn, item=dict(message, text="")))
                for chunk in (answer[:2], answer[2:]):
                    send(method="item/agentMessage/delta", params=dict(threadId=tid, turnId=turn,
                         itemId="other" if self.inject("delta-id") else item["id"],
                         delta="other" if self.inject("delta-text") else chunk))
            send(method="item/completed", params=dict(threadId=tid, turnId=turn, item=message))
            if self.inject("summary"):
                message["text"] = "contradictory"
            send(method="turn/completed", params=dict(threadId=tid, turn=dict(
                 opening, status="completed", items=[message])))
            if self.inject(role + "-trailing"):
                send(method="item/tool/call", id=99, params={})
            await writer.drain()
        finally:
            writer.close()
            await writer.wait_closed()


class TestRunner(unittest.IsolatedAsyncioTestCase):
    async def exercise(self, fault=None, *, notify_first=False, replay=None):
        peers = Peers(fault, notify_first=notify_first)
        peers.replay = replay
        try:
            result = await asyncio.wait_for(run(peers.connect), 3)
            self.assertEqual(result, "stopped" if fault else "transport-joined")
            self.assertTrue(peers.roots)
            if fault:
                self.assertTrue(peers.injected, "peer stopped before injecting fault")
            if fault == "pending-replay":
                self.assertNotIn("challenge_read", peers.calls)
            if fault in ("network", "shell", "effective", "server", "approval", "resource",
                         "saved-thread", "active-thread", "thread-model", "foreign-project", "attached"):
                self.assertEqual(peers.calls, [])
            if fault in ("same-thread", "child-extra"):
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
                self.assertTrue(peers.event_delivered)
                self.assertTrue(peers.parent_result == dict(version=1, value=peers.report["value"]))
                self.assertTrue(all(peers.report["value"] not in text for text in peers.prompts))
            return peers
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

    async def test_join_and_replay_across_fresh_assignments(self):
        first = await self.exercise()
        second = await self.exercise()
        self.assertTrue(first.report["generation"] != second.report["generation"])
        self.assertTrue(first.report["value"] != second.report["value"])
        for peer in (first, second):
            receipt = peer.receipts["report_submit"]
            self.assertTrue(peer.receipts["receipt_read"] == receipt)
            self.assertTrue(peer.report["value"] not in receipt.lower())
        self.assertTrue(first.receipts != second.receipts)
        stale = await self.exercise("previous-report", replay=first.report)
        self.assertFalse(stale.event_delivered)
        self.assertTrue(stale.parent_result is None)
        self.assertNotIn("receipt_read", stale.calls)

    async def test_receipt_matches_the_rust_and_node_vector_and_binds_the_generation(self):
        fixtures = Path(__file__).resolve().parent.parent / "fixtures"
        request = json.loads((fixtures / "research-file-request.json").read_bytes())
        expected = (fixtures / "research-file-receipt.json").read_text().removesuffix("\n")
        answer = request["report"]["findings"][0]["answer"]

        async def with_generation(generation):
            # Only this test uses the public fixture value. Keep call IDs random.
            supplied = iter((generation, answer))
            with patch("research.secrets") as entropy:
                entropy.token_hex.side_effect = lambda n: next(supplied) if n == 16 else secrets.token_hex(n)
                return await self.exercise()

        original = await with_generation("1")
        self.assertTrue(original.receipts == dict(report_submit=expected, receipt_read=expected))
        fresh = await with_generation("2")
        self.assertTrue(fresh.receipts["receipt_read"] != expected)

    async def test_turn_notification_can_precede_matching_reply(self):
        await self.exercise(notify_first=True)
        await self.exercise("turn-mismatch", notify_first=True)

    async def test_another_childs_receipt_cannot_release_the_parent(self):
        first = await self.exercise()
        for tool in ("report_submit", "receipt_read"):
            for channel in ("completion", "output"):
                with self.subTest(tool=tool, channel=channel):
                    stale = await self.exercise(f"stale-{channel}-{tool}", replay=first.receipts[tool])
                    self.assertFalse(stale.event_delivered)
                    self.assertTrue(stale.parent_result is None)
                    if tool == "report_submit":
                        # The provider may have issued a call while the session
                        # was still checking the completion on its own stream.
                        self.assertNotIn("receipt_read", stale.receipts.keys())

    async def test_fresh_threads_and_consistent_turns(self):
        for fault in ("prior-turn", "parent-thread", "persistent", "wrong-root",
                      "saved-thread", "active-thread", "thread-model", "foreign-project", "attached",
                      "thread-version", "thread-provider", "numeric-network",
                      "same-thread", "turn-status", "turn-root", "turn-mismatch", "summary"):
            with self.subTest(fault=fault):
                await self.exercise(fault)

    async def test_no_contradictory_history_or_trailing_requests(self):
        for fault in ("session-id", "repeated-message-id", "wrong-message-role",
                      "delta-id", "delta-text", "parent-trailing", "child-trailing"):
            with self.subTest(fault=fault):
                await self.exercise(fault)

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
