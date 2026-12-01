import http.client
import json
import threading
import unittest

from codex_terminal_color_preflight import TRANSCRIPT
from codex_terminal_color_response import MAX_BODY, MODEL, make_server


def user_message(text):
    return {"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}


class ResponseFixtureTests(unittest.TestCase):
    def setUp(self):
        self.server = make_server()
        worker = threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01})
        worker.start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(worker.join, 2)
        self.addCleanup(self.server.shutdown)

    def request(self, method, path, body=None, headers=None):
        connection = http.client.HTTPConnection(*self.server.server_address, timeout=2)
        try:
            connection.request(method, path, body, headers or {})
            response = connection.getresponse()
            return response.status, response.getheader("Content-Type"), response.read()
        finally:
            connection.close()

    def post(self, *messages, **headers):
        payload = json.dumps({"model": MODEL, "stream": True, "input": list(messages)})
        return self.request("POST", "/v1/responses", payload, {"Content-Type": "application/json", **headers})

    def test_streams_the_exact_synthetic_answer_on_loopback(self):
        self.assertEqual(self.server.server_address[0], "127.0.0.1")
        request = user_message(TRANSCRIPT["prompt"])
        status, kind, body = self.post(request)
        self.assertEqual((status, kind), (200, "text/event-stream"))
        events = []
        for frame in body.decode().strip().split("\n\n"):
            name, data = frame.split("\n")
            event = json.loads(data.removeprefix("data: "))
            self.assertEqual(name, "event: " + event["type"])
            events.append(event)
        self.assertEqual([event["type"] for event in events], [
            "response.created", "response.output_item.added", "response.output_text.delta",
            "response.output_item.done", "response.completed",
        ])
        self.assertEqual(events[2]["delta"], TRANSCRIPT["assistant"])
        item = events[3]["item"]
        self.assertEqual((item["type"], item["role"]), ("message", "assistant"))
        self.assertEqual(item["content"], [{"type": "output_text", "text": TRANSCRIPT["assistant"]}])
        self.assertEqual(events[4]["response"]["id"], events[0]["response"]["id"])
        self.assertEqual(self.post(request)[2], body)

    def test_refuses_unexpected_latest_user_input_without_echo(self):
        status, _, body = self.post(user_message(TRANSCRIPT["prompt"]), user_message("private marker"))
        self.assertEqual(status, 400)
        self.assertNotIn(b"private marker", body)

    def test_refuses_credentials_and_unexpected_routes(self):
        status, _, body = self.post(user_message(TRANSCRIPT["prompt"]), Authorization="Bearer fixture-marker")
        self.assertEqual(status, 400)
        self.assertNotIn(b"fixture-marker", body)
        self.assertEqual(self.request("POST", "/v1/other", b"{}")[0], 404)

    def test_refuses_large_or_malformed_requests(self):
        self.assertEqual(self.request("POST", "/v1/responses", b"", {"Content-Length": str(MAX_BODY + 1)})[0], 413)
        self.assertEqual(self.request("POST", "/v1/responses", b"{", {"Content-Type": "application/json"})[0], 400)

if __name__ == "__main__":
    unittest.main()
