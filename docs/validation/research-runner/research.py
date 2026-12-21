"""Single-use research script. All values and identities live for one run."""
import asyncio
import hashlib
import json
import os
import re
import secrets
import stat


def check(condition):
    if not condition:
        raise ValueError("rejected")


def encode(value):
    return json.dumps(value, separators=(",", ":"), allow_nan=False)


def decode(data):
    def unique(pairs):
        obj = dict(pairs)
        check(len(obj) == len(pairs))
        return obj

    return json.loads(data, object_pairs_hook=unique, parse_constant=lambda _: check(False))


def tool(name, *keys):
    return dict(name=name, description="Offline research fixture " + name,
                inputSchema=dict(type="object", additionalProperties=False, required=list(keys),
                                 properties={key: {"type": "string"} for key in keys}))


TOOLS = {
    "parent": [tool("wait_for_run_event")],
    "child": [tool("challenge_read"), tool("context_read"),
              tool("report_submit", "generation", "value"), tool("receipt_read")],
}
INSTRUCTIONS = "Use only the assigned fixture tools."
PROMPTS = {"parent": "Wait for this assignment's event and return its version and value.",
           "child": "Read context and challenge.txt, submit the value and check the receipt."}


class Assignment:
    def __init__(self, stack, root):
        self.waiting = asyncio.Event()
        self.finished = asyncio.Event()
        self.generation = secrets.token_hex(16)
        self.report = None
        self.root = root
        data = (secrets.token_hex(16) + "\n").encode()
        self.digest = hashlib.sha256(data).digest()
        self.path = root / "challenge.txt"
        self.path.write_bytes(data)
        self.directory = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
        stack.callback(os.close, self.directory)
        self.original = self.open_file()
        stack.callback(os.close, self.original)

    def open_file(self):
        return os.open("challenge.txt", os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK,
                       dir_fd=self.directory)

    def read(self):
        check(os.path.samestat(os.lstat(self.root), os.fstat(self.directory)))
        check(os.listdir(self.directory) == ["challenge.txt"])
        fd = self.open_file()
        try:
            info = os.fstat(fd)
            check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and info.st_size == 33)
            check(os.path.samestat(info, os.fstat(self.original)))
            data = os.read(fd, 34)
            check(re.fullmatch(rb"[0-9a-f]{32}\n", data) and hashlib.sha256(data).digest() == self.digest)
            return data[:-1].decode()
        finally:
            os.close(fd)


def output_text(output):
    if isinstance(output, list):
        check(len(output) in (1, 2) and all(i["type"] == "input_text" for i in output))
        output = "".join(i["text"] for i in output)
    return re.sub(r"\AWall time: [0-9]+(?:\.[0-9]+)? seconds\s*Output:\s*", "", output)


class Script:
    def __init__(self, role, assignment):
        self.role = role
        self.assignment = assignment
        self.tools = {t["name"]: t for t in TOOLS[role]}
        self.steps = (["wait_for_run_event"] if role == "parent" else
                      ["context_read", "challenge_read", "report_submit", "receipt_read"])
        self.thread = self.turn = self.pending = self.answer = None
        self.calls = {}
        self.history = []
        self.value = None
        self.initialized = False
        self.listed = False

    async def rpc(self, msg):
        check(msg["jsonrpc"] == "2.0")
        method = msg["method"]
        if method == "initialize":
            check(not self.initialized)
            self.initialized = True
            return dict(protocolVersion="2025-06-18", capabilities={"tools": {}},
                        serverInfo=dict(name="ork610", version="1"))
        check(self.initialized)
        if method == "notifications/initialized":
            check("id" not in msg)
            return None
        if method == "tools/list":
            check(not msg.get("params", {}).get("cursor"))
            self.listed = True
            return dict(tools=list(self.tools.values()))
        check(method == "tools/call" and self.listed and self.pending)
        call = self.pending
        args = msg["params"].get("arguments", {})
        check(msg["params"]["name"] == call["name"] and args == call["args"])
        check(not call["claimed"])
        call["claimed"] = True
        a = self.assignment
        if call["name"] == "wait_for_run_event":
            a.waiting.set()
            await a.finished.wait()
            result = a.report
        elif call["name"] == "context_read":
            result = dict(generation=a.generation)
        elif call["name"] == "challenge_read":
            result = dict(value=a.read())
        elif call["name"] == "report_submit":
            check(a.report is None and args["generation"] == a.generation and args["value"] == a.read())
            a.report = dict(version=1, **args)
            result = dict(version=1)
        else:
            check(a.report is not None)
            result = dict(version=1)
        call["text"] = encode(result)
        return dict(content=[dict(type="text", text=call["text"])])

    def completion(self, item):
        call = self.calls[item["id"]]
        check(item["server"] == "ork610" and item["tool"] == call["name"])
        check(item["arguments"] == call["args"] and item["status"] == "completed")
        check(item.get("error") is None and not call["seen"] and "text" in call)
        check(item["result"].get("isError", False) is False)
        check(item["result"]["content"] == [dict(type="text", text=call["text"])])
        call["seen"] = True

    def provider(self, body, thread):
        check(self.turn and thread == self.thread and self.answer is None)
        check(body["model"] == "ork610-scripted" and body["stream"] is True)
        expected = {"mcp__ork610__" + n: t["inputSchema"] for n, t in self.tools.items()}
        check(len(body["tools"]) == len(expected))
        for entry in body["tools"]:
            check(entry["type"] == "function" and expected.pop(entry["name"]) == entry["parameters"])
        check(body.get("previous_response_id") is None)
        inputs = body["input"]
        if not self.pending:
            check(len(inputs) == 2)
            for entry, role, text in zip(inputs, ("developer", "user"), (INSTRUCTIONS, PROMPTS[self.role])):
                expected_message = dict(type="message", role=role, content=[dict(type="input_text", text=text)])
                if "id" in entry:
                    check(re.fullmatch(r"msg_(?:input_)?[a-f0-9-]{36}", entry["id"]))
                    expected_message["id"] = entry["id"]
                check(entry == expected_message)
        else:
            call = self.pending
            check(inputs[:-2] == self.history and inputs[-2] == call["issued"])
            last = inputs[-1]
            check(last == dict(type="function_call_output", call_id=call["id"], output=last["output"]))
            text = output_text(last["output"])
            check(text == call["text"])
            payload = decode(text)
            if call["name"] == "context_read":
                self.generation = payload["generation"]
            if call["name"] == "challenge_read":
                self.value = payload["value"]
            if call["name"] == "wait_for_run_event":
                check(payload == self.assignment.report)
                self.value = encode(dict(version=payload["version"], value=payload["value"]))
            self.pending = None
        self.history = inputs
        if not self.steps:
            self.answer = self.value if self.role == "parent" else "submitted"
            return dict(type="message", role="assistant", id="fixture-answer",
                        content=[dict(type="output_text", text=self.answer)])
        name = self.steps.pop(0)
        args = dict(generation=self.generation, value=self.value) if name == "report_submit" else {}
        key = "call_" + secrets.token_hex(12)
        self.pending = self.calls[key] = dict(id=key, name=name, args=args, claimed=False, seen=False)
        self.pending["issued"] = dict(type="function_call", call_id=key,
                                      name="mcp__ork610__" + name, arguments=encode(args))
        return self.pending["issued"]
