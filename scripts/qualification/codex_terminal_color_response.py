"""Serve the terminal color trial's synthetic response on loopback."""

import json
from http.server import BaseHTTPRequestHandler, HTTPServer

from codex_terminal_color_preflight import TRANSCRIPT


MODEL = "gpt-5.5"
MAX_BODY = 1024 * 1024


def fixture_events() -> bytes:
    answer = TRANSCRIPT["assistant"]
    response = {"id": "resp_terminal_color_fixture"}
    item = {
        "id": "msg_terminal_color_fixture",
        "type": "message",
        "role": "assistant",
        "phase": "final_answer",
        "content": [],
    }
    events = (
        {"type": "response.created", "response": response},
        {"type": "response.output_item.added", "item": item},
        {"type": "response.output_text.delta", "delta": answer},
        {"type": "response.output_item.done", "item": {
            **item, "content": [{"type": "output_text", "text": answer}],
        }},
        {"type": "response.completed", "response": {**response, "end_turn": True}},
    )
    return "".join(f"event: {event['type']}\ndata: {json.dumps(event)}\n\n" for event in events).encode()


def is_fixture_request(payload) -> bool:
    if (not isinstance(payload, dict) or payload.get("model") != MODEL
            or payload.get("stream") is not True or not isinstance(payload.get("input"), list)):
        return False
    for message in reversed(payload["input"]):
        if isinstance(message, dict) and message.get("role") == "user":
            return message.get("content") == [{"type": "input_text", "text": TRANSCRIPT["prompt"]}]
    return False


class FixtureHandler(BaseHTTPRequestHandler):
    def setup(self):
        self.request.settimeout(5)
        super().setup()

    def log_message(self, *_args):
        # Keep request paths, bodies and headers out of the fixture output.
        pass

    def respond(self, content_type: str, body: bytes):
        self.send_response(200)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        if self.path != "/v1/responses":
            self.send_error(404)
            return
        if (self.headers.get("Authorization") is not None
                or self.headers.get("Transfer-Encoding") is not None
                or self.headers.get("Content-Encoding", "identity") != "identity"):
            self.send_error(400)
            return
        try:
            size = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self.send_error(400)
            return
        if size > MAX_BODY:
            self.send_error(413)
            return
        if size <= 0 or self.headers.get_content_type() != "application/json":
            self.send_error(400)
            return
        try:
            body = self.rfile.read(size)
            if len(body) != size or not is_fixture_request(json.loads(body)):
                self.send_error(400)
                return
        except (ValueError, RecursionError):
            self.send_error(400)
            return
        self.respond("text/event-stream", fixture_events())


def make_server() -> HTTPServer:
    return HTTPServer(("127.0.0.1", 0), FixtureHandler)


def main() -> None:
    with make_server() as server:
        _, port = server.server_address
        print(json.dumps({"base_url": f"http://127.0.0.1:{port}/v1", "model": MODEL,
                          "prompt": TRANSCRIPT["prompt"]}), flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            return


if __name__ == "__main__":
    main()
