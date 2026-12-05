"""Bounded, passive receipt observer for the local startup fixture."""
import base64
import hashlib
import json
import re

LIMIT = 256 * 1024
GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def _require(condition):
    if not condition:
        raise ValueError("Invalid startup wire exchange")


def _unique_object(pairs):
    obj = {}
    for key, value in pairs:
        _require(key not in obj)
        obj[key] = value
    return obj


def _reject_constant(_):
    raise ValueError("Invalid startup wire JSON")


class WireObserver:
    """Inspect copies of bytes in forwarding order; never write to the wire."""

    def __init__(self):
        self._buffer = {d: bytearray() for d in ("client", "server")}
        self._total = dict.fromkeys(self._buffer, 0)
        self._fragment = dict.fromkeys(self._buffer)
        self._closed = set()
        self._expected_accept = None
        self._upgraded = False
        self._pending = {}
        self._seen = set()
        self._initialized = False
        self._initialized_notification = False
        self._qualified = False
        self._compat_pages = 0
        self._compat_cursor = None
        self._failed = False
        self._finished = False

    @property
    def initialized(self):
        return self._initialized and not self._failed

    @property
    def qualified(self):
        return self._qualified and not self._failed

    def feed(self, direction, data):
        try:
            _require(not self._failed and not self._finished
                     and direction in self._buffer)
            self._total[direction] += len(data)
            _require(self._total[direction] <= LIMIT)
            self._buffer[direction].extend(data)
            if not self._upgraded:
                self._handshake(direction)
            if self._upgraded:
                for side in ("client", "server"):
                    self._frames(side)
        except (ValueError, UnicodeError, RecursionError, TypeError):
            self._failed = True
            raise ValueError("Invalid startup wire exchange") from None

    def finish(self):
        try:
            _require(not self._failed)
            if self._upgraded:
                _require(not any(self._buffer.values())
                         and all(value is None for value in self._fragment.values())
                         and self._initialized_notification and not self._pending)
            else:
                _require(not any(self._total.values()))
            self._finished = True
        except ValueError:
            self._failed = True
            raise ValueError("Incomplete startup wire exchange") from None

    def _handshake(self, direction):
        buf = self._buffer[direction]
        if direction == "client" and self._expected_accept is not None:
            _require(not buf)
            return
        end = buf.find(b"\r\n\r\n")
        if end < 0:
            return
        lines = bytes(buf[:end]).decode("ascii").split("\r\n")
        del buf[:end + 4]
        first, *lines = lines
        headers = {}
        for line in lines:
            name, separator, value = line.partition(":")
            name = name.lower()
            _require(separator and re.fullmatch(r"[!#$%&'*+.^_`|~0-9a-z-]+", name)
                     and name not in headers)
            headers[name] = value.strip()
        _require(headers.get("upgrade", "").lower() == "websocket"
                 and "upgrade" in [v.strip() for v in
                                   headers.get("connection", "").lower().split(",")]
                 and "transfer-encoding" not in headers
                 and headers.get("content-length", "0") == "0"
                 and "sec-websocket-extensions" not in headers
                 and "sec-websocket-protocol" not in headers)
        if direction == "client":
            _require(re.fullmatch(r"GET \S+ HTTP/1\.1", first)
                     and headers.get("host")
                     and headers.get("sec-websocket-version") == "13"
                     and not buf)
            key = headers.get("sec-websocket-key", "").encode("ascii")
            _require(len(base64.b64decode(key, validate=True)) == 16)
            self._expected_accept = base64.b64encode(hashlib.sha1(key + GUID).digest())
        else:
            _require(self._expected_accept is not None
                     and re.fullmatch(r"HTTP/1\.1 101(?: .*)?", first)
                     and headers.get("sec-websocket-accept", "").encode("ascii")
                     == self._expected_accept)
            self._upgraded = True

    def _frames(self, direction):
        buf = self._buffer[direction]
        while len(buf) >= 2:
            first, second = buf[:2]
            final, opcode, masked = bool(first & 128), first & 15, bool(second & 128)
            _require(direction not in self._closed and not first & 112
                     and opcode in (0, 1, 8, 9, 10)
                     and masked == (direction == "client"))
            length = second & 127
            offset = 2
            if length >= 126:
                size = 2 if length == 126 else 8
                if len(buf) < offset + size:
                    return
                length = int.from_bytes(buf[offset:offset + size], "big")
                _require(length >= (126 if size == 2 else 65536))
                offset += size
            _require(length <= LIMIT)
            if opcode >= 8:
                _require(final and length <= 125)
            end = offset + (4 if masked else 0) + length
            _require(end <= LIMIT)
            if len(buf) < end:
                return
            mask = bytes(buf[offset:offset + 4]) if masked else None
            payload = bytes(buf[offset + (4 if masked else 0):end])
            del buf[:end]
            if mask is not None:
                payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
            if opcode == 8:
                _require(len(payload) != 1)
                if len(payload) >= 2:
                    code = int.from_bytes(payload[:2], "big")
                    _require(code in (1000, 1001, 1002, 1003, 1007, 1008, 1009,
                                      1010, 1011, 1012, 1013, 1014) or 3000 <= code < 5000)
                    payload[2:].decode("utf-8")
                self._closed.add(direction)
                continue
            if opcode in (9, 10):
                continue
            _require(not self._closed)
            previous = self._fragment[direction]
            _require((opcode == 0) == (previous is not None))
            message = (previous or b"") + payload
            if not final:
                self._fragment[direction] = message
                continue
            self._fragment[direction] = None
            self._message(direction, message)

    def _message(self, direction, payload):
        obj = json.loads(payload.decode("utf-8"), object_pairs_hook=_unique_object,
                         parse_constant=_reject_constant)
        _require(isinstance(obj, dict)
                 and ("jsonrpc" not in obj or obj["jsonrpc"] == "2.0"))
        has_id = "id" in obj
        if has_id:
            request_id = obj["id"]
            _require(type(request_id) in (int, str))
        if "method" in obj:
            method = obj["method"]
            _require(isinstance(method, str) and "result" not in obj and "error" not in obj)
            if direction == "server":
                # Notifications carry no receipt and cannot initiate another request.
                _require(not has_id and not method.startswith(("account/login", "thread/", "turn/")))
                return
            if method == "initialized":
                _require(not has_id and self.initialized and not self._initialized_notification)
                self._initialized_notification = True
                return
            _require(has_id and not self._pending)
            repeated_compat = (method == "experimentalFeature/list"
                               and request_id == "tui-daemon-features"
                               and self._compat_cursor is not None)
            _require(request_id not in self._seen or repeated_compat)
            if method == "initialize":
                _require(not self._seen and isinstance(obj.get("params"), dict))
            elif method == "account/read":
                params = obj.get("params")
                _require(self._initialized_notification and not self.qualified
                         and isinstance(params, dict) and params.get("refreshToken") is False)
            elif method == "experimentalFeature/list":
                params = obj.get("params")
                _require(self._initialized_notification and request_id == "tui-daemon-features"
                         and isinstance(params, dict) and params.get("limit") == 100
                         and params.get("threadId") is None
                         and params.get("cursor") == self._compat_cursor
                         and self._compat_pages < 10)
                self._compat_pages += 1
            else:
                _require(False)
            self._seen.add(request_id)
            self._pending[request_id] = method
            return
        _require(direction == "server" and has_id and request_id in self._pending
                 and "result" in obj and "error" not in obj)
        result = obj["result"]
        _require(isinstance(result, dict))
        method = self._pending.pop(request_id)
        if method == "initialize":
            self._initialized = True
        elif method == "experimentalFeature/list":
            cursor = result.get("nextCursor")
            _require(isinstance(result.get("data"), list) and len(result["data"]) <= 100
                     and (cursor is None or isinstance(cursor, str) and 0 < len(cursor) <= 1024))
            self._compat_cursor = cursor
        else:
            _require("account" in result and result["account"] is None
                     and result.get("requiresOpenaiAuth") is True)
            self._qualified = True
