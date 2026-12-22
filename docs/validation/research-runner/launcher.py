"""Offline packet preparation and explicitly gated transport trial. Never issues approval."""
import asyncio
from hashlib import sha256
import json
import os
from pathlib import Path
import secrets
import signal
import stat
import sys
import time


HERE = Path(__file__).resolve().parent
SOURCES = ("launcher.py", "owner.py", "runner.py", "endpoint.py", "research.py")
BINARY_SHA = "c1b28ffe0db1902e6b4e0c8c7df8c028cd0f4509e248ed13e0008bd3923df6f2"
PYTHON_SHA = "de598544fe9820c083bc3e8dbbf0f658dbcfe08f71c3280e3bdb96c694179b19"
LIFETIME = 24 * 3600
STAGING = Path("/private/tmp")


def require(ok):
    if not ok:
        raise ValueError("denied")


def canonical(obj):
    return (json.dumps(obj, sort_keys=True, separators=(",", ":")) + "\n").encode()


def verify_host():
    require(sys.platform == "darwin" and os.uname().machine == "arm64")
    require(sys.flags.isolated and sys.dont_write_bytecode)
    require(sha256(Path(sys.executable).resolve().read_bytes()).hexdigest() == PYTHON_SHA)


def check_location(root):
    require(root.parent == STAGING and root.name.startswith("ork610-research."))
    require(root.is_absolute() and root == root.resolve())
    for directory in root.parents:
        for marker in (".git", ".codex", "AGENTS.md", "AGENTS.override.md"):
            try:
                (directory / marker).lstat()
            except FileNotFoundError:
                continue
            raise ValueError("project context")


def private_root(root):
    check_location(root)
    info = root.lstat()
    require(root == root.resolve(strict=True) and stat.S_ISDIR(info.st_mode))
    require(info.st_uid == os.getuid() and stat.S_IMODE(info.st_mode) == 0o700)
    return [info.st_dev, info.st_ino]


def checked_file(path, *, executable=False):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        info = os.fstat(fd)
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.getuid() and info.st_nlink == 1)
        require(stat.S_IMODE(info.st_mode) == (0o500 if executable else 0o400))
        require(info.st_size <= (300_000_000 if executable else 128 * 1024))
        if not executable:
            return stream.read(128 * 1024 + 1)
        digest = sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
        require(digest.hexdigest() == BINARY_SHA)


def create(path, data, mode=0o400):
    # A partial write is terminal. In particular never unlink a spent marker.
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, mode)
    with os.fdopen(fd, "wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(fd)
    directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)


def manifest(root, issued, nonce):
    identity = private_root(root)
    checked_file(root / "codex", executable=True)
    scripts = {name: sha256(checked_file(root / name)).hexdigest() for name in SOURCES}
    require(scripts["launcher.py"] == sha256(Path(__file__).read_bytes()).hexdigest())
    return canonical(dict(scope="ork610-transport-only-v1", directory=str(root), identity=identity,
                          issued=issued, expires=issued + LIFETIME, nonce=nonce,
                          python=PYTHON_SHA, codex=BINARY_SHA, sources=scripts,
                          processes=2, turns=2, retries=0, ordinaryChildren=0))


def prepare(root, binary):
    verify_host()
    check_location(root)
    require(binary.is_file() and binary.stat().st_size <= 300_000_000)
    data = binary.read_bytes()
    require(sha256(data).hexdigest() == BINARY_SHA)
    root.mkdir(mode=0o700)
    private_root(root)
    create(root / "codex", data, 0o500)
    for name in SOURCES:
        create(root / name, (HERE / name).read_bytes())
    seal = manifest(root, int(time.time()), secrets.token_hex(16))
    create(root / "seal.json", seal)
    return sha256(seal).hexdigest()


def verify(root, digest, *, spent):
    verify_host()
    private_root(root)
    expected = set(SOURCES) | {"codex", "seal.json", "approval.json"}
    if spent:
        expected.update(("spent", "work"))
        require(checked_file(root / "spent") == digest.encode("ascii"))
    require(set(os.listdir(root)) == expected)
    raw = checked_file(root / "seal.json")
    require(sha256(raw).hexdigest() == digest)
    seal = json.loads(raw)
    issued = seal["issued"]
    require(type(issued) is int and issued <= time.time() < issued + LIFETIME)
    require(raw == manifest(root, issued, seal["nonce"]))
    decision = canonical(dict(decision="approve-once", packet=digest))
    require(checked_file(root / "approval.json") == decision)
    require(time.time() < issued + LIFETIME)


def consume(root, digest):
    verify(root, digest, spent=False)
    create(root / "spent", digest.encode("ascii"))


async def supervise(root, digest):
    import owner
    loop = asyncio.get_running_loop()
    stop = asyncio.Event()
    for sig in (signal.SIGINT, signal.SIGTERM):
        loop.add_signal_handler(sig, stop.set)
    try:
        return await owner.qualify(root, lambda: verify(root, digest, spent=True), stop)
    finally:
        for sig in (signal.SIGINT, signal.SIGTERM):
            loop.remove_signal_handler(sig)


def execute(root, digest):
    # Use the trusted checkout entry point. Only import matching sealed sources.
    require(HERE != root)
    private_root(root)
    for name in SOURCES:
        require((HERE / name).read_bytes() == checked_file(root / name))
    consume(root, digest)
    sys.path.insert(0, str(root))
    try:
        receipt = asyncio.run(supervise(root, digest))
    finally:
        sys.path.pop(0)
    create(root / "receipt.json", canonical(dict(packet=digest, **receipt)))
    return receipt["outcome"]


def main():
    os.umask(0o077)
    try:
        _, action, directory, value = sys.argv
        if action == "prepare":
            print(prepare(Path(directory), Path(value)))
            return 0
        require(action == "run")
        result = execute(Path(directory), value)
        print(result)
        return 0 if result == "transport-joined" else 1
    except (Exception, KeyboardInterrupt, asyncio.CancelledError):
        print("stopped")
        return 1


if __name__ == "__main__":
    sys.exit(main())
