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


def encode(value, *, sort_keys=False):
    return json.dumps(value, separators=(",", ":"), allow_nan=False, sort_keys=sort_keys)


def decode(data):
    def unique(pairs):
        obj = dict(pairs)
        check(len(obj) == len(pairs))
        return obj

    return json.loads(data, object_pairs_hook=unique, parse_constant=lambda _: check(False))


def tool(name, *keys):
    return dict(type="function", deferLoading=False, name=name, description="Offline research fixture " + name,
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


def report_receipt(generation, value, line_digest):
    # The same synthetic assignment as research-file.test.mjs. The fixed label
    # "fixture" keeps a host path out of the report. All fields are ASCII.
    def digest(text):
        return hashlib.sha256(text.encode("ascii")).hexdigest()

    config = dict(root="fixture", digest=line_digest)
    report = dict(
        schemaVersion=1, reportId="original", reportVersion=1, author=dict(kind="child"),
        runId="run", planId="plan", planRevision=1, taskId="challenge",
        reservationId="reservation-1", childSessionId="child-1",
        configurationDigest=digest(encode(config, sort_keys=True)),
        sidecarGeneration=digest("sidecar"), launchGeneration=digest("launch-" + generation),
        questionIds=["value"], uncertainties=[], blockers=[], limitations=[], recommendations=[],
        findings=[dict(questionIds=["value"], answer=value, classification="established",
                       evidenceReferenceIds=["challenge"])],
        evidenceReferences=[dict(kind="file", id="challenge", path="challenge.txt",
                                 revision="fixture-base", location="bytes:0-33", excerptDigest=line_digest)])
    head = dict(reportId=report["reportId"], reportVersion=report["reportVersion"],
                contentDigest=digest("orkworks.research-report.v1\n" + encode(report, sort_keys=True)))
    body = encode(dict(schemaVersion=1, acceptedHead=head), sort_keys=True)
    check(value not in body.lower())
    return body


class Assignment:
    # One ordered path, with no retry or second child. Only these constants
    # can cross the receipt boundary, never a role or tool from a peer.
    STEPS = (
        "fixture-ready",
        "parent-initialized", "parent-configured", "parent-thread", "parent-turn", "parent-waiting",
        "child-initialized", "child-configured", "child-thread", "child-turn",
        "context-read", "challenge-read", "report-staged", "receipt-read", "child-completed",
        "event-delivered", "parent-completed",
    )

    def __init__(self, stack, root):
        self.waiting = asyncio.Event()
        self.finished = asyncio.Event()
        self.generation = secrets.token_hex(16)
        self.report = None
        self.receipt = None
        self.root = root
        data = (secrets.token_hex(16) + "\n").encode()
        self.digest = hashlib.sha256(data).digest()
        self.path = root / "challenge.txt"
        self.path.write_bytes(data)
        self.directory = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW | os.O_RDONLY)
        stack.callback(os.close, self.directory)
        self.original = self.open_file()
        stack.callback(os.close, self.original)
        self._step = 0

    @property
    def last_verified(self):
        return self.STEPS[self._step]

    def advance(self, step):
        check(self._step + 1 < len(self.STEPS) and step == self.STEPS[self._step + 1])
        self._step += 1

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
    # Codex can serialize one plain text result as a string or an input_text item.
    if isinstance(output, list):
        item, = output
        check(item == dict(type="input_text", text=item["text"]))
        return item["text"]
    return output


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
        self.item_ids = set()
        self.value = None

    async def invoke(self, params):
        call = self.pending
        check(call and not call["claimed"])
        check(params == dict(threadId=self.thread, turnId=self.turn, callId=call["id"],
                             namespace=None, tool=call["name"], arguments=call["args"]))
        args = call["args"]
        call["claimed"] = True
        a = self.assignment
        if call["name"] == "wait_for_run_event":
            a.advance("parent-waiting")
            a.waiting.set()
            await a.finished.wait()
            check(a.last_verified == "child-completed")
            text = encode(a.report)
        elif call["name"] == "context_read":
            a.advance("context-read")
            text = encode(dict(generation=a.generation))
        elif call["name"] == "challenge_read":
            text = encode(dict(value=a.read()))
            a.advance("challenge-read")
        elif call["name"] == "report_submit":
            check(a.report is None and args["generation"] == a.generation and args["value"] == a.read())
            text = report_receipt(a.generation, args["value"], a.digest.hex())
            a.advance("report-staged")
            a.report = dict(version=1, **args)
            a.receipt = text
        else:
            check(call["name"] == "receipt_read" and a.report is not None and a.receipt is not None)
            a.advance("receipt-read")
            text = a.receipt
        call["text"] = text
        return dict(success=True, contentItems=[dict(type="inputText", text=text)])

    def observe(self, item, started):
        call = self.calls[item["id"]]
        check(item["namespace"] is None and item["tool"] == call["name"])
        check(item["arguments"] == call["args"] and item.get("error") is None)
        if started:
            check(call is self.pending and not call["claimed"] and item["status"] == "inProgress")
            check(item.get("contentItems") is None and item.get("success") is None)
            return
        check(call["claimed"] and not call["seen"] and item["status"] == "completed")
        check(item["success"] is True and item["contentItems"] == [dict(type="inputText", text=call["text"])])
        call["seen"] = True

    def match_history_item(self, item, expected, prefix):
        # Codex assigns missing wire IDs with ThreadContextIds::next_item.
        if "id" in item:
            key = item["id"]
            if prefix == "msg" and expected["role"] == "user" and key.startswith("msg_input_"):
                prefix = "msg_input"
            version = "[47]" if prefix == "msg_input" else "7"
            check(re.fullmatch(prefix + r"_[a-f0-9]{8}-[a-f0-9]{4}-" + version
                               + r"[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}", key))
            check(key not in self.item_ids)
            self.item_ids.add(key)
            expected = dict(expected, id=key)
        check(item == expected)

    def provider(self, body, thread):
        check(self.turn and thread == self.thread and self.answer is None)
        check(body["model"] == "ork610-scripted" and body["stream"] is True)
        expected = {name: dict(type="function", name=name, description=t["description"],
                               strict=False, parameters=t["inputSchema"]) for name, t in self.tools.items()}
        check(len(body["tools"]) == len(expected))
        for entry in body["tools"]:
            # Python considers zero equal to False. Compare typed JSON values.
            check(json.dumps(entry, sort_keys=True) == json.dumps(expected.pop(entry["name"]), sort_keys=True))
        check(body.get("previous_response_id") is None)
        inputs = body["input"]
        if not self.pending:
            check(len(inputs) == 2)
            for entry, role, text in zip(inputs, ("developer", "user"), (INSTRUCTIONS, PROMPTS[self.role])):
                expected_message = dict(type="message", role=role, content=[dict(type="input_text", text=text)])
                self.match_history_item(entry, expected_message, "msg")
        else:
            call = self.pending
            check(inputs[:-2] == self.history)
            self.match_history_item(inputs[-2], call["issued"], "fc")
            last = inputs[-1]
            output = dict(type="function_call_output", call_id=call["id"], output=last["output"])
            self.match_history_item(last, output, "fco")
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
                self.assignment.advance("event-delivered")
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
                                      name=name, arguments=encode(args))
        return self.pending["issued"]
