"""Bounded serial messages and receipt checks for the hosted NTFS preflight."""

from hashlib import sha256
import json
from math import isfinite

from ntfs_registry_durability import read_marker


MAX_FRAME_BYTES = 16 * 1024
_MAX_CONTAINER_DEPTH = 32


def _unique_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate hosted NTFS frame field")
    return fields


def _finite_float(text):
    number = float(text)
    if not isfinite(number):
        raise ValueError("nonfinite hosted NTFS frame number")
    return number


def _check_depth(value, level=0):
    if isinstance(value, dict):
        children = value.values()
    elif isinstance(value, (list, tuple)):
        children = value
    else:
        return
    if level == _MAX_CONTAINER_DEPTH:
        raise ValueError("hosted NTFS frame is nested too deeply")
    for child in children:
        _check_depth(child, level + 1)


def read_frame(stream):
    """Read one LF-terminated object from a binary stream."""
    line = stream.readline(MAX_FRAME_BYTES)
    if len(line) > MAX_FRAME_BYTES or not line.endswith(b"\n"):
        raise ValueError("incomplete or oversized hosted NTFS frame")
    try:
        frame = json.loads(line.decode("ascii"), object_pairs_hook=_unique_fields,
                           parse_constant=_finite_float, parse_float=_finite_float)
    except (ValueError, RecursionError) as error:
        raise ValueError("invalid hosted NTFS frame JSON") from error
    if not isinstance(frame, dict):
        raise ValueError("expected a hosted NTFS frame object")
    _check_depth(frame)
    return frame


def _encode_frame(message):
    if not isinstance(message, dict):
        raise ValueError("expected a hosted NTFS frame object")
    _check_depth(message)
    try:
        line = json.dumps(message, ensure_ascii=True, allow_nan=False, sort_keys=True,
                          separators=(",", ":")).encode("ascii") + b"\n"
    except (TypeError, RecursionError) as error:
        raise ValueError("invalid hosted NTFS frame JSON") from error
    if len(line) > MAX_FRAME_BYTES:
        raise ValueError("oversized hosted NTFS frame")
    return line


def write_frame(stream, message):
    """Write and flush one canonical frame on a binary stream."""
    line = _encode_frame(message)
    if stream.write(line) != len(line):
        raise OSError("short hosted NTFS frame write")
    stream.flush()


def frame_digest(message):
    return sha256(_encode_frame(message)).hexdigest()


def expect(frame, kind, nonce, fields=()):
    if not isinstance(frame, dict) or frame.keys() != {"kind", "nonce", *fields}:
        raise ValueError("invalid hosted NTFS frame fields")
    if frame["kind"] != kind or frame["nonce"] != nonce:
        raise ValueError("unexpected hosted NTFS frame kind or nonce")
    return frame


def verify_publish_marker(marker, *, volume, nonce, previous=None):
    return read_marker(_encode_frame(marker), volume=volume, case="initial", nonce=nonce,
                       previous=previous)


def verify_recovery(recovery, marker):
    """Require the exact read-only recovery receipt expected from a validated marker."""
    expected = {
        "parent": marker["parent"],
        "directories": marker["directories"],
        "lock": marker["lock"],
        "registry": marker["stage"],
        "pending": None,
    }
    if recovery != expected:
        raise ValueError("hosted NTFS recovery differs from publication marker")
