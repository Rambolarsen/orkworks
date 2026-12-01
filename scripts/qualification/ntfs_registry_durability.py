"""Local Windows NTFS writer and recovery reader for synthetic #2376 controls.

Only owned scratch roots and the two pinned v1 documents are accepted. The
caller supplies a marker observer. This module has no guest control entry point.
"""

import base64
from contextlib import contextmanager, ExitStack
import ctypes as c
from ctypes import wintypes as w
from hashlib import sha256
import json
from pathlib import Path
import re
import sys
from sysconfig import get_platform


ROOT_PREFIX = "orkworks-2376-fixture-"
MAX_BYTES = 8 * 1024
EPOCH = "73" * 16
DOS_LOCATOR = base64.b64encode(r"C:\fixture\.git".encode("utf-16-le")).decode("ascii")


def _registry(registrations):
    return json.dumps(
        {"schemaVersion": 1, "registryEpoch": EPOCH, "registrations": registrations},
        sort_keys=True,
        separators=(",", ":"),
    ).encode("ascii")


OLD = _registry([])
NEW = _registry([{
    "schemaVersion": 1,
    "registryEpoch": EPOCH,
    "repositoryId": "repo-" + "37" * 16,
    "canonicalCommonDirectory": {"encoding": "windows-utf16le", "base64": DOS_LOCATOR},
    "commonDirectoryObject": {
        "platform": "windows", "mechanismVersion": 1, "volumeId": "0000000000000001",
        "fileId": "01010101010101010101010101010101",
    },
    "state": "active",
}])
OLD_DIGEST = "ae6fbb70165d17ba86ee75f288b3f8cc922b3a89be68e747189633eaae32cdac"
NEW_DIGEST = "9049da21231959b3d98636db20dafba3685c13d17f60d21a323816e9c191db21"

READ_ATTRIBUTES = 0x80
GENERIC_READ = 0x80000000
GENERIC_WRITE = 0x40000000
SHARE_READ_WRITE = 3
OPEN_REPARSE_POINT = 0x00200000
BACKUP_SEMANTICS = 0x02000000
CREATE_NEW, OPEN_EXISTING, OPEN_ALWAYS = 1, 3, 4
REPLACE_EXISTING, WRITE_THROUGH = 1, 8
DRIVE_FIXED = 3
ERROR_FILE_NOT_FOUND = 2
REPARSE_POINT = 0x400


class _StandardInfo(c.Structure):
    _fields_ = [
        ("allocation", c.c_int64), ("size", c.c_int64), ("links", w.DWORD),
        ("delete_pending", c.c_ubyte), ("directory", c.c_ubyte),
    ]


class _FileIdInfo(c.Structure):
    _fields_ = [("volume", c.c_uint64), ("identifier", c.c_ubyte * 16)]


class _Overlapped(c.Structure):
    _fields_ = [
        ("internal", c.c_size_t), ("internal_high", c.c_size_t),
        ("offset", w.DWORD), ("offset_high", w.DWORD), ("event", w.HANDLE),
    ]


def _check(result):
    if not result:
        raise c.WinError(c.get_last_error())


class _Windows:
    def __init__(self):
        if sys.platform != "win32" or get_platform() != "win-amd64":
            raise OSError("fixture requires x64 Windows Python")
        if c.WinDLL("shell32").IsUserAnAdmin():
            raise ValueError("fixture requires a non-elevated writer")
        k = c.WinDLL("kernel32", use_last_error=True)

        def bind(name, result, *args):
            function = getattr(k, name)
            function.restype, function.argtypes = result, args
            return function

        handle, dword, ptr = w.HANDLE, w.DWORD, c.c_void_p
        dword_out = c.POINTER(dword)
        self.create = bind("CreateFileW", handle, w.LPCWSTR, dword, dword, ptr,
                           dword, dword, handle)
        self.close = bind("CloseHandle", w.BOOL, handle)
        self.info = bind("GetFileInformationByHandleEx", w.BOOL, handle, c.c_int,
                         ptr, dword)
        self.get_temp_path = bind("GetTempPathW", dword, dword, w.LPWSTR)
        self.drive = bind("GetDriveTypeW", w.UINT, w.LPCWSTR)
        self.volume = bind("GetVolumeInformationByHandleW", w.BOOL, handle,
                           w.LPWSTR, dword, ptr, ptr, ptr, w.LPWSTR, dword)
        self.lock = bind("LockFileEx", w.BOOL, handle, dword, dword, dword, dword,
                         c.POINTER(_Overlapped))
        self.read = bind("ReadFile", w.BOOL, handle, ptr, dword, dword_out, ptr)
        self.write = bind("WriteFile", w.BOOL, handle, ptr, dword, dword_out, ptr)
        self.flush = bind("FlushFileBuffers", w.BOOL, handle)
        self.move = bind("MoveFileExW", w.BOOL, w.LPCWSTR, w.LPCWSTR, dword)

    def temp_path(self):
        # GetTempPathW reports the configured path without writing a probe.
        path = c.create_unicode_buffer(261)
        length = self.get_temp_path(len(path), path)
        _check(length)
        if length >= len(path):
            raise ValueError("Windows temporary path exceeds the Win32 bound")
        return Path(path.value)

    @contextmanager
    def open(self, path, access, disposition=OPEN_EXISTING, *, directory=False,
             missing_ok=False):
        flags = OPEN_REPARSE_POINT | (BACKUP_SEMANTICS if directory else 0)
        handle = self.create(str(path), access, SHARE_READ_WRITE, None, disposition,
                             flags, None)
        if handle == c.c_void_p(-1).value:
            error = c.get_last_error()
            if missing_ok and error == ERROR_FILE_NOT_FOUND:
                yield None
                return
            raise c.WinError(error)
        try:
            self.verify_kind(handle, directory)
            yield handle
        finally:
            _check(self.close(handle))

    def verify_kind(self, handle, directory):
        tags = (w.DWORD * 2)()
        _check(self.info(handle, 9, c.byref(tags), c.sizeof(tags)))  # FileAttributeTagInfo
        info = _StandardInfo()
        _check(self.info(handle, 1, c.byref(info), c.sizeof(info)))  # FileStandardInfo
        if (tags[0] & REPARSE_POINT or bool(info.directory) != directory
                or info.delete_pending or (not directory and info.links != 1)):
            raise ValueError("fixture requires a normal one-link file or directory")

    def identity(self, handle):
        info = _FileIdInfo()
        _check(self.info(handle, 18, c.byref(info), c.sizeof(info)))  # FileIdInfo
        file_id = bytes(info.identifier)
        if not any(file_id):
            raise ValueError("fixture file identity unavailable")
        return {"volume": format(info.volume, "016x"), "fileId": file_id.hex()}


def _verified_scratch_root(api, root):
    canonical = root.resolve(strict=True)
    temp = api.temp_path().resolve(strict=True)
    if (canonical != root or canonical.parent != temp or not canonical.name.startswith(ROOT_PREFIX)
            or len(canonical.drive) != 2 or canonical.drive[1] != ":"):
        raise ValueError("expected a direct owned scratch directory on a local drive")
    return canonical


@contextmanager
def _parent(api, root, first_use=False):
    root = _verified_scratch_root(api, root)
    if api.drive(root.anchor) != DRIVE_FIXED:
        raise ValueError("fixture requires a fixed drive")
    with ExitStack() as stack:
        # An attributes-only handle does not enforce delete sharing on these directories.
        held_root = stack.enter_context(api.open(root, GENERIC_READ, directory=True))
        filesystem = c.create_unicode_buffer(16)
        _check(api.volume(held_root, None, 0, None, None, None, filesystem, len(filesystem)))
        if filesystem.value != "NTFS":
            raise ValueError("fixture requires NTFS")
        volume = api.identity(held_root)["volume"]
        parent = root
        for part in ("repository-identities", "v1"):
            parent = parent / part
            if first_use:
                parent.mkdir()
            directory = stack.enter_context(api.open(parent, GENERIC_READ, directory=True))
            if api.identity(directory)["volume"] != volume:
                raise ValueError("fixture directory crossed a volume")
        yield parent, api.identity(directory)


def _path_identity(api, path, directory=False):
    with api.open(path, READ_ATTRIBUTES, directory=directory) as handle:
        return api.identity(handle)


@contextmanager
def _registry_lock(api, parent, create=False):
    path = parent / "registry.lock"
    access = GENERIC_READ | GENERIC_WRITE if create else GENERIC_READ
    with api.open(path, access, OPEN_ALWAYS if create else OPEN_EXISTING) as handle:
        # Nonblocking exclusive one-byte lock. The scratch run has one writer.
        _check(api.lock(handle, 3, 0, 1, 0, c.byref(_Overlapped())))
        identity = api.identity(handle)
        if _path_identity(api, path) != identity:
            raise ValueError("fixture lock was replaced")
        yield identity


def _observe(api, path):
    with api.open(path, GENERIC_READ, missing_ok=True) as handle:
        if handle is None:
            return None
        buf = c.create_string_buffer(MAX_BYTES + 1)
        count = w.DWORD()
        _check(api.read(handle, buf, len(buf), c.byref(count), None))
        data = buf.raw[:count.value]
        digest = sha256(data).hexdigest()
        if (data, digest) not in ((OLD, OLD_DIGEST), (NEW, NEW_DIGEST)):
            raise ValueError("registry contains unpinned fixture bytes")
        return {**api.identity(handle), "sha256": digest}


def publish(root, case, nonce, marker):
    """Offer the two cut points while the same writer holds the registry lock."""
    if case not in ("initial", "first-use", "replacement"):
        raise ValueError("unknown fixture publication case")
    if not isinstance(nonce, str) or not re.fullmatch("[A-Za-z0-9-]{1,64}", nonce):
        raise ValueError("invalid fixture nonce")
    replace = case == "replacement"
    api = _Windows()
    with _parent(api, root, first_use=case == "first-use") as (parent, parent_id):
        with _registry_lock(api, parent, create=True) as lock_id:
            target = parent / "registry.json"
            pending = parent / "registry.pending"
            prior = _observe(api, target)
            if (replace and (prior is None or prior["sha256"] != OLD_DIGEST)
                    or not replace and prior is not None):
                raise ValueError("fixture target differs from the expected seed")
            with api.open(pending, GENERIC_WRITE, CREATE_NEW) as stage:
                count = w.DWORD()
                _check(api.write(stage, c.create_string_buffer(NEW), len(NEW),
                                 c.byref(count), None))
                if count.value != len(NEW):
                    raise OSError("short fixture write")
                _check(api.flush(stage))
                stage_id = api.identity(stage)
            staged = _observe(api, pending)
            if staged != {**stage_id, "sha256": NEW_DIGEST}:
                raise ValueError("fixture stage changed")
            receipt = {"case": case, "nonce": nonce, "parent": parent_id,
                       "lock": lock_id, "prior": prior, "stage": staged}
            marker({**receipt, "phase": "before-move"})
            if (_path_identity(api, parent, directory=True) != parent_id
                    or _path_identity(api, parent / "registry.lock") != lock_id
                    or _observe(api, target) != prior or _observe(api, pending) != staged):
                raise ValueError("fixture path changed before publication")
            flags = WRITE_THROUGH | (REPLACE_EXISTING if replace else 0)
            _check(api.move(str(pending), str(target), flags))
            if _observe(api, target) != staged or _observe(api, pending) is not None:
                raise ValueError("fixture publication could not be confirmed")
            marker({**receipt, "phase": "after-move"})


def read_recovery(root):
    """Read exact known bytes under the existing lock before any repair."""
    api = _Windows()
    with _parent(api, root) as (parent, parent_id):
        with _registry_lock(api, parent) as lock_id:
            return {"parent": parent_id, "lock": lock_id,
                    "registry": _observe(api, parent / "registry.json"),
                    "pending": _observe(api, parent / "registry.pending")}