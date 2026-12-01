"""Local Windows NTFS writer and recovery reader for synthetic #2376 controls.

Only owned scratch roots and the two pinned v1 documents are accepted. The
caller supplies a marker observer. This module has no guest control entry point.
"""

import base64
from contextlib import contextmanager, ExitStack
import ctypes as c
from ctypes import wintypes as w
from dataclasses import dataclass
from hashlib import sha256
import json
from pathlib import Path
import re
import sys
from sysconfig import get_platform

from ntfs_registry_durability_acl import OwnerAcl, READ_CONTROL


ROOT_PREFIX = "orkworks-2376-fixture-"
MAX_BYTES = 8 * 1024
MAX_MARKER_BYTES = 16 * 1024
CASES = ("initial", "first-use", "replacement")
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
        self.create_directory = bind("CreateDirectoryW", w.BOOL, w.LPCWSTR, ptr)
        self.drive = bind("GetDriveTypeW", w.UINT, w.LPCWSTR)
        self.volume = bind("GetVolumeInformationByHandleW", w.BOOL, handle,
                           w.LPWSTR, dword, ptr, ptr, ptr, w.LPWSTR, dword)
        self.lock = bind("LockFileEx", w.BOOL, handle, dword, dword, dword, dword,
                         c.POINTER(_Overlapped))
        self.read = bind("ReadFile", w.BOOL, handle, ptr, dword, dword_out, ptr)
        self.write = bind("WriteFile", w.BOOL, handle, ptr, dword, dword_out, ptr)
        self.flush = bind("FlushFileBuffers", w.BOOL, handle)
        self.move = bind("MoveFileExW", w.BOOL, w.LPCWSTR, w.LPCWSTR, dword)
        self.acl = OwnerAcl()

    def mkdir(self, path):
        _check(self.create_directory(str(path), c.byref(self.acl.attributes)))

    @contextmanager
    def open(self, path, access, disposition=OPEN_EXISTING, *, directory=False,
             missing_ok=False, private=False):
        flags = OPEN_REPARSE_POINT | (BACKUP_SEMANTICS if directory else 0)
        security = None
        if private:
            access |= READ_CONTROL
            if disposition != OPEN_EXISTING:
                security = c.byref(self.acl.attributes)
        handle = self.create(str(path), access, SHARE_READ_WRITE, security, disposition,
                             flags, None)
        if handle == c.c_void_p(-1).value:
            error = c.get_last_error()
            if missing_ok and error == ERROR_FILE_NOT_FOUND:
                yield None
                return
            raise c.WinError(error)
        try:
            self.verify_kind(handle, directory)
            if private:
                self.acl.verify(handle)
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


@dataclass(frozen=True)
class ScratchBase:
    anchor: Path
    path: Path
    volume: str
    file_id: str
    ancestor_ids: tuple[str, ...]


def _hold_anchor(api, anchor, stack, scratch=None):
    # The caller approves the anchor's namespace custody. Walk its exact path
    # from the fixed volume root without following any component.
    if not anchor.is_absolute() or len(anchor.drive) != 2 or ".." in anchor.parts:
        raise ValueError("expected a fixed-drive scratch anchor")
    path = Path(anchor.anchor)
    if api.drive(path.anchor) != DRIVE_FIXED:
        raise ValueError("fixture requires a fixed drive")
    root = stack.enter_context(api.open(path, GENERIC_READ, directory=True))
    filesystem = c.create_unicode_buffer(16)
    _check(api.volume(root, None, 0, None, None, None, filesystem, len(filesystem)))
    if filesystem.value != "NTFS":
        raise ValueError("fixture requires NTFS")
    root_id = api.identity(root)
    volume = root_id["volume"]
    if scratch is not None:
        if volume != scratch.volume:
            raise ValueError("fixture scratch volume changed")
        if (len(scratch.ancestor_ids) != len(anchor.parts)
                or root_id["fileId"] != scratch.ancestor_ids[0]):
            raise ValueError("fixture scratch ancestor identity changed")
    ancestor_ids = [root_id["fileId"]]
    for index, part in enumerate(anchor.parts[1:], start=1):
        path = path / part
        handle = stack.enter_context(api.open(path, GENERIC_READ, directory=True))
        identity = api.identity(handle)
        if identity["volume"] != volume:
            raise ValueError("fixture directory crossed a volume")
        file_id = identity["fileId"]
        if scratch is not None and file_id != scratch.ancestor_ids[index]:
            raise ValueError("fixture scratch ancestor identity changed")
        ancestor_ids.append(file_id)
    if path.resolve(strict=True) != path:
        raise ValueError("expected a canonical scratch anchor")
    return volume, tuple(ancestor_ids)


def _verify_base_path(anchor, path):
    if path.parent != anchor or not re.fullmatch(ROOT_PREFIX + r"[0-9a-f]{32}", path.name):
        raise ValueError("expected a direct owned scratch directory")


def create_base(anchor, path):
    """Create a unique private child of the runner's approved anchor."""
    _verify_base_path(anchor, path)
    api = _Windows()
    with ExitStack() as stack:
        volume, ancestors = _hold_anchor(api, anchor, stack)
        api.mkdir(path)
        with api.open(path, GENERIC_READ, directory=True, private=True) as handle:
            identity = api.identity(handle)
            if identity["volume"] != volume:
                raise ValueError("fixture directory crossed a volume")
            return ScratchBase(anchor, path, volume, identity["fileId"], ancestors)


@contextmanager
def _parent(api, scratch, first_use=False, expected_directories=None):
    parts = ("repository-identities", "v1")
    if expected_directories is not None and len(expected_directories) != len(parts):
        raise ValueError("fixture recovery directory identity changed")
    _verify_base_path(scratch.anchor, scratch.path)
    with ExitStack() as stack:
        volume, _ = _hold_anchor(api, scratch.anchor, stack, scratch)
        parent = scratch.path
        handle = stack.enter_context(api.open(parent, GENERIC_READ, directory=True, private=True))
        if api.identity(handle) != {"volume": volume, "fileId": scratch.file_id}:
            raise ValueError("fixture scratch identity changed")
        directories = []
        for index, part in enumerate(parts):
            parent = parent / part
            if first_use:
                api.mkdir(parent)
            directory = stack.enter_context(
                api.open(parent, GENERIC_READ, directory=True, private=True)
            )
            identity = api.identity(directory)
            if identity["volume"] != volume:
                raise ValueError("fixture directory crossed a volume")
            if expected_directories is not None and identity != expected_directories[index]:
                raise ValueError("fixture recovery directory identity changed")
            directories.append(identity)
        yield parent, directories


def _path_identity(api, path, directory=False):
    with api.open(path, READ_ATTRIBUTES, directory=directory, private=True) as handle:
        return api.identity(handle)


@contextmanager
def _registry_lock(api, parent, create=False, expected=None):
    path = parent / "registry.lock"
    access = GENERIC_READ | GENERIC_WRITE if create else GENERIC_READ
    with api.open(path, access, OPEN_ALWAYS if create else OPEN_EXISTING, private=True) as handle:
        identity = api.identity(handle)
        if expected is not None and identity != expected:
            raise ValueError("fixture recovery lock identity changed")
        # Nonblocking exclusive one-byte lock. The scratch run has one writer.
        _check(api.lock(handle, 3, 0, 1, 0, c.byref(_Overlapped())))
        if _path_identity(api, path) != identity:
            raise ValueError("fixture lock was replaced")
        yield identity


def _observe(api, path):
    with api.open(path, GENERIC_READ, missing_ok=True, private=True) as handle:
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


def _write_all(api, handle, data):
    count = w.DWORD()
    _check(api.write(handle, c.create_string_buffer(data), len(data), c.byref(count), None))
    if count.value != len(data):
        raise OSError("short fixture write")


def _unique_marker_fields(pairs):
    fields = dict(pairs)
    if len(fields) != len(pairs):
        raise ValueError("duplicate fixture marker field")
    return fields


def read_marker(line, *, volume, case, nonce, previous=None):
    """Validate one complete fixture receipt against this run's expectations."""
    if len(line) > MAX_MARKER_BYTES or not line.endswith(b"\n") or line.count(b"\n") != 1:
        raise ValueError("invalid fixture marker frame")
    try:
        marker = json.loads(line.decode("ascii"), object_pairs_hook=_unique_marker_fields)
    except (ValueError, RecursionError) as error:
        raise ValueError("invalid fixture marker JSON") from error

    fields = {"case", "phase", "nonce", "parent", "directories", "lock", "prior", "stage"}
    if not isinstance(marker, dict) or marker.keys() != fields:
        raise ValueError("invalid fixture marker fields")
    if case not in CASES or marker["case"] != case or marker["nonce"] != nonce:
        raise ValueError("fixture marker belongs to another run")
    if previous is None:
        ordered = marker["phase"] == "before-move"
    else:
        ordered = (previous["phase"] == "before-move"
                   and marker == {**previous, "phase": "after-move"})
    if not ordered:
        raise ValueError("unexpected fixture marker phase or changed witnesses")

    def file_id(witness, digest=None):
        keys = {"volume", "fileId"} if digest is None else {"volume", "fileId", "sha256"}
        if not isinstance(witness, dict) or witness.keys() != keys or witness["volume"] != volume:
            raise ValueError("invalid fixture marker identity")
        identifier = witness["fileId"]
        if (not isinstance(identifier, str) or not re.fullmatch("[0-9a-f]{32}", identifier)
                or identifier == "0" * 32 or (digest is not None and witness["sha256"] != digest)):
            raise ValueError("invalid fixture marker identity or digest")
        return identifier

    directories = marker["directories"]
    if not isinstance(directories, list) or len(directories) != 2 or marker["parent"] != directories[-1]:
        raise ValueError("invalid fixture marker directory chain")
    identities = [file_id(directory) for directory in directories]
    identities.extend((file_id(marker["lock"]), file_id(marker["stage"], NEW_DIGEST)))
    if case == "replacement":
        identities.append(file_id(marker["prior"], OLD_DIGEST))
    elif marker["prior"] is not None:
        raise ValueError("unexpected prior fixture record")
    if len(set(identities)) != len(identities):
        raise ValueError("fixture marker identifies different objects by the same ID")
    return marker


def publish(scratch, case, nonce, marker):
    """Offer the two cut points while the same writer holds the registry lock."""
    if case not in CASES:
        raise ValueError("unknown fixture publication case")
    if not isinstance(nonce, str) or not re.fullmatch("[A-Za-z0-9-]{1,64}", nonce):
        raise ValueError("invalid fixture nonce")
    replace = case == "replacement"
    api = _Windows()
    with _parent(api, scratch, first_use=case == "first-use") as (parent, directories):
        parent_id = directories[-1]
        with _registry_lock(api, parent, create=True) as lock_id:
            target = parent / "registry.json"
            pending = parent / "registry.pending"
            prior = _observe(api, target)
            if (replace and (prior is None or prior["sha256"] != OLD_DIGEST)
                    or not replace and prior is not None):
                raise ValueError("fixture target differs from the expected seed")
            with api.open(pending, GENERIC_WRITE, CREATE_NEW, private=True) as stage:
                _write_all(api, stage, NEW)
                _check(api.flush(stage))
                stage_id = api.identity(stage)
            staged = _observe(api, pending)
            if staged != {**stage_id, "sha256": NEW_DIGEST}:
                raise ValueError("fixture stage changed")
            receipt = {"case": case, "nonce": nonce, "parent": parent_id,
                       "directories": directories, "lock": lock_id, "prior": prior, "stage": staged}
            marker({**receipt, "phase": "before-move"})
            if (_path_identity(api, parent, directory=True) != parent_id
                    or _path_identity(api, parent / "registry.lock") != lock_id
                    or _observe(api, target) != prior or _observe(api, pending) != staged):
                raise ValueError("fixture path changed before publication")
            flags = WRITE_THROUGH | (REPLACE_EXISTING if replace else 0)
            try:
                _check(api.move(str(pending), str(target), flags))
                if _observe(api, target) != staged or _observe(api, pending) is not None:
                    raise ValueError("published fixture identity or bytes changed")
            except (OSError, ValueError) as error:
                raise ValueError("fixture publication unconfirmed") from error
            marker({**receipt, "phase": "after-move"})


def read_recovery(scratch, expected=None):
    """Read the existing exact fixture bytes and optionally bind to a marker."""
    expected_directories = lock_expected = None
    if expected is not None:
        expected_directories = expected.get("directories")
        lock_expected = expected.get("lock")
        if expected_directories is None or lock_expected is None or expected.get("parent") is None:
            raise ValueError("incomplete recovery marker")
    api = _Windows()
    with _parent(api, scratch, expected_directories=expected_directories) as (parent, directories):
        parent_id = directories[-1]
        if expected is not None and parent_id != expected["parent"]:
            raise ValueError("fixture recovery parent identity changed")
        with _registry_lock(api, parent, expected=lock_expected) as lock_id:
            return {"parent": parent_id, "directories": directories, "lock": lock_id,
                    "registry": _observe(api, parent / "registry.json"),
                    "pending": _observe(api, parent / "registry.pending")}
