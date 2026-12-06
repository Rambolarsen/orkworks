import base64
import hashlib
import importlib.util
import json
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location(
    "startup_wire", Path(__file__).parents[1] / "qualify-codex-startup-wire.py"
)
wire = importlib.util.module_from_spec(spec)
spec.loader.exec_module(wire)

KEY = "dGhlIHNhbXBsZSBub25jZQ=="
ACCEPT = base64.b64encode(hashlib.sha1(
    (KEY + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()
).digest()).decode()
REQUEST = (
    "GET / HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\n"
    "Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n"
    f"Sec-WebSocket-Key: {KEY}\r\n\r\n"
).encode()
RESPONSE = (
    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
    f"Connection: Upgrade\r\nSec-WebSocket-Accept: {ACCEPT}\r\n\r\n"
).encode()


def frame(direction, message, opcode=1, final=True):
    payload = json.dumps(message).encode() if isinstance(message, dict) else message
    mask = b"abcd" if direction == "client" else b""
    length = len(payload)
    prefix = bytes([(128 if final else 0) | opcode])
    flag = 128 if mask else 0
    if length < 126:
        prefix += bytes([flag | length])
    elif length < 65536:
        prefix += bytes([flag | 126]) + length.to_bytes(2, "big")
    else:
        prefix += bytes([flag | 127]) + length.to_bytes(8, "big")
    if mask:
        payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
    return prefix + mask + payload


def send(observer, direction, message, **kwargs):
    for chunk in frame(direction, message, **kwargs):
        observer.feed(direction, bytes([chunk]))


def upgraded():
    observer = wire.WireObserver()
    for direction, message in [("client", REQUEST), ("server", RESPONSE)]:
        for chunk in message:
            observer.feed(direction, bytes([chunk]))
    return observer


def initialized():
    observer = upgraded()
    send(observer, "client", {"id": 1, "method": "initialize", "params": {}})
    send(observer, "server", {"id": 1, "result": {}})
    assert observer.initialized
    send(observer, "client", {"method": "initialized"})
    return observer


def account_request(observer):
    send(observer, "client", {"id": 2, "method": "account/read",
                              "params": {"refreshToken": False}})


def account_response(observer, request_id=2):
    send(observer, "server", {"id": request_id, "result": {
        "account": None, "requiresOpenaiAuth": True
    }})


class StartupWireTests(unittest.TestCase):
    def test_valid_fragmented_exchange(self):
        observer = initialized()
        account_request(observer)
        self.assertFalse(observer.qualified)
        response = b'{"id":2,"result":{"account":null,"requiresOpenaiAuth":true}}'
        send(observer, "server", response[:20], final=False)
        send(observer, "server", b"ping", opcode=9)
        send(observer, "client", b"ping", opcode=10)
        send(observer, "server", response[20:], opcode=0)
        self.assertTrue(observer.qualified)
        observer.finish()

    def test_compatibility_pages_do_not_qualify_account(self):
        observer = initialized()
        for cursor, next_cursor in [(None, "page2"), ("page2", None)]:
            send(observer, "client", {"id": "tui-daemon-features",
                "method": "experimentalFeature/list", "params": {"limit": 100, "cursor": cursor}})
            send(observer, "server", {"id": "tui-daemon-features",
                "result": {"data": [], "nextCursor": next_cursor}})
            self.assertFalse(observer.qualified)
        observer.finish()

    def test_unsettled_request_fails(self):
        observer = initialized()
        account_request(observer)
        with self.assertRaises(ValueError):
            observer.finish()

    def test_discovery_only(self):
        observer = wire.WireObserver()
        observer.finish()
        self.assertFalse(observer.qualified)

    def test_wrong_id(self):
        observer = initialized()
        account_request(observer)
        with self.assertRaises(ValueError):
            account_response(observer, 3)
        self.assertFalse(observer.qualified)

    def test_failed_backend(self):
        observer = initialized()
        account_request(observer)
        with self.assertRaises(ValueError):
            send(observer, "server", {"id": 2, "error": {"code": -1}})
        self.assertFalse(observer.qualified)

    def test_oversize(self):
        observer = upgraded()
        with self.assertRaises(ValueError):
            observer.feed("server", b"x" * (256 * 1024 + 1))

    def test_partial_frame(self):
        observer = upgraded()
        observer.feed("server", b"\x81")
        with self.assertRaises(ValueError):
            observer.finish()

    def test_unauthorized_requests(self):
        for method in ("account/login/start", "thread/start", "turn/start"):
            with self.subTest(method=method):
                observer = initialized()
                with self.assertRaises(ValueError):
                    send(observer, "client", {"id": 2, "method": method})

    def test_duplicate_id(self):
        observer = initialized()
        with self.assertRaises(ValueError):
            send(observer, "client", {"id": 1, "method": "account/read",
                                      "params": {"refreshToken": False}})

    def test_invalid_mask(self):
        observer = upgraded()
        with self.assertRaises(ValueError):
            observer.feed("client", frame("server", {"method": "initialized"}))

    def test_bad_handshake(self):
        observer = wire.WireObserver()
        observer.feed("client", REQUEST)
        with self.assertRaises(ValueError):
            observer.feed("server", RESPONSE.replace(ACCEPT.encode(), b"wrong"))

    def test_refresh_disallowed(self):
        observer = initialized()
        with self.assertRaises(ValueError):
            send(observer, "client", {"id": 2, "method": "account/read",
                                      "params": {"refreshToken": True}})

    def test_account_status_not_signed_out(self):
        observer = initialized()
        account_request(observer)
        with self.assertRaises(ValueError):
            send(observer, "server", {"id": 2, "result": {"account": {},
                                                          "requiresOpenaiAuth": True}})
        self.assertFalse(observer.qualified)


if __name__ == "__main__":
    unittest.main()
