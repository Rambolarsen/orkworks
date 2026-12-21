"""Bounded, single-run loopback endpoints for MCP and scripted Responses."""
import asyncio
import secrets
from research import check, decode, encode


class Endpoint:
    def __init__(self, scripts):
        self.routes = {}
        for script in scripts:
            self.routes["/" + secrets.token_hex(24)] = script
        self.tasks = {}
        self.closing = False
        self.failed = asyncio.Event()
        self.remaining = 32
        self.budget = 8 << 20

    async def __aenter__(self):
        self.server = await asyncio.start_server(self.accept, "127.0.0.1", 0, limit=16384)
        self.host = "127.0.0.1:" + str(self.server.sockets[0].getsockname()[1])
        return self

    def url(self, script):
        path = next(path for path, owner in self.routes.items() if owner is script)
        return "http://" + self.host + path

    async def __aexit__(self, *exc):
        self.closing = True
        self.server.close()
        tasks = self.tasks.copy()
        for task, writer in tasks.items():
            writer.close()
            task.cancel()
        await asyncio.gather(*tasks, return_exceptions=True)
        await asyncio.gather(*(w.wait_closed() for w in tasks.values()), return_exceptions=True)
        await self.server.wait_closed()
        check(not self.failed.is_set())

    def accept(self, reader, writer):
        self.remaining -= 1
        if self.closing or self.remaining < 0 or len(self.tasks) >= 6 or self.failed.is_set():
            self.failed.set()
            writer.close()
            return
        task = asyncio.create_task(self.handle(reader, writer))
        self.tasks[task] = writer
        task.add_done_callback(self.completed)

    def completed(self, task):
        self.tasks.pop(task)
        if not task.cancelled() and task.exception() is not None:
            self.failed.set()

    async def handle(self, reader, writer):
        try:
            head = await reader.readuntil(b"\r\n\r\n")
            first, *lines = head[:-4].decode("ascii").split("\r\n")
            method, path, protocol = first.split(" ")
            check(protocol == "HTTP/1.1")
            headers = {}
            for line in lines:
                name, value = line.split(":", 1)
                name = name.lower()
                check(name not in headers and name.strip() == name)
                headers[name] = value.strip()
            check(headers["host"] == self.host and not {"origin", "transfer-encoding", "authorization",
                  "cookie", "content-encoding", "expect"}.intersection(headers))
            root, suffix = path[1:].split("/", 1)
            script = self.routes["/" + root]
            check(suffix in ("mcp", "v1/responses"))
            if method == "GET" and suffix == "mcp":
                writer.write(b"HTTP/1.1 405 Method Not Allowed\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                await writer.drain()
                return
            check(method == "POST" and headers["content-type"].split(";")[0] == "application/json")
            check(headers["content-length"].isdigit())
            size = int(headers["content-length"])
            check(0 < size <= min(self.budget, 1 << 20))
            self.budget -= size
            body = decode((await reader.readexactly(size)).decode("utf8"))
            status = "200 OK"
            if suffix == "mcp":
                result = await script.rpc(body)
                mime = "application/json"
                if result is None:
                    status, data = "202 Accepted", b""
                else:
                    data = encode(dict(jsonrpc="2.0", id=body["id"], result=result)).encode()
            else:
                item = script.provider(body, headers["thread-id"])
                response = dict(id="resp_" + secrets.token_hex(8))
                events = [dict(type="response.created", response=response),
                          dict(type="response.output_item.done", item=item),
                          dict(type="response.completed", response=response)]
                mime = "text/event-stream"
                data = "".join("data: " + encode(event) + "\n\n" for event in events).encode()
            writer.write((f"HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nConnection: close\r\n"
                          f"Content-Length: {len(data)}\r\n\r\n").encode() + data)
            await writer.drain()
        except Exception:
            self.failed.set()
        finally:
            writer.close()
            await writer.wait_closed()
