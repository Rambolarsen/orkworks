"""POSIX process lifetime for the isolated research transport only."""
import asyncio
from contextlib import ExitStack
from enum import Enum
import os
import shutil
import signal
import stat

from research import Assignment, check
from runner import exchange, TIMEOUT


GRACE = 2
STDERR = 256 * 1024
STDOUT = 4 << 20
STORAGE = 32 << 20
ROLES = ("parent", "child")


class StorageSymlink(ValueError):
    pass


def check_storage(root):
    # Observational limits, not a filesystem quota. Never follow symlinks.
    pending = [root]
    remaining = STORAGE
    entries = 1024
    while pending:
        with os.scandir(pending.pop()) as listing:
            for entry in listing:
                entries -= 1
                check(entries >= 0)
                info = entry.stat(follow_symlinks=False)
                if stat.S_ISDIR(info.st_mode):
                    pending.append(entry.path)
                    continue
                if stat.S_ISLNK(info.st_mode):
                    raise StorageSymlink()
                check(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
                remaining -= info.st_size
                check(remaining >= 0 and info.st_size <= 8 << 20)


def gone(pid):
    try:
        os.killpg(pid, 0)
    except ProcessLookupError:
        return True
    return False


async def settle(process):
    deadline = asyncio.get_running_loop().time() + GRACE
    while process.returncode is None or not gone(process.pid):
        if asyncio.get_running_loop().time() >= deadline:
            return False
        await asyncio.sleep(0.025)
    return True


class Shutdown(Enum):
    CLEAN = "clean"
    NONZERO = "nonzero-exit"
    SIGNAL = "signal-exit"
    FORCED = "forced-shutdown"
    UNCONFIRMED = "group-unconfirmed"


async def shutdown(process):
    process.stdin.close()
    if await settle(process):
        if process.returncode == 0:
            return Shutdown.CLEAN
        return Shutdown.SIGNAL if process.returncode < 0 else Shutdown.NONZERO
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            pass
        if await settle(process):
            # Forced cleanup is never evidence of a successful exchange.
            return Shutdown.FORCED
    return Shutdown.UNCONFIRMED


class Owner:
    def __init__(self, root, validate, stop):
        self.root = root
        self.validate = validate
        self.work = root / "work"
        self.work_fd = None
        self.assignment = None
        self.children = []
        self.readers = []
        self.failed = stop if stop is not None else asyncio.Event()
        self.reason = None

    def record(self, reason):
        # Keep the first observed failure, even if shutdown finds another.
        if self.reason is None:
            self.reason = reason

    def sample_storage(self):
        try:
            check_storage(self.work)
        except StorageSymlink:
            self.record("storage-symlink")
            raise
        except (OSError, ValueError):
            self.record("storage")
            raise

    def validate_packet(self):
        try:
            self.validate()
        except Exception:
            self.record("validation")
            raise

    def verify_input(self, step):
        try:
            check(self.assignment.last_verified == step)
            self.assignment.read()
        except (OSError, ValueError):
            self.record("assignment")
            raise

    def owns_work(self):
        return self.work_fd is not None and os.path.samestat(
            os.fstat(self.work_fd), self.work.lstat())

    async def pump(self, source, remaining, target=None):
        try:
            while True:
                block = await source.read(65536)
                if not block:
                    break
                remaining -= len(block)
                check(remaining >= 0)
                if target is not None:
                    target.feed_data(block)
        except Exception:
            self.record("output")
            self.failed.set()
        finally:
            if target is not None:
                target.feed_eof()

    async def connect(self, role, home, cwd):
        index = len(self.children)
        check(index < len(ROLES) and role == ROLES[index])
        user = self.work / (role + "-user")
        temp = self.work / (role + "-tmp")
        check(cwd == self.work / role and home == temp / "codex")
        user.mkdir(mode=0o700)
        env = dict(HOME=str(user), CODEX_HOME=str(home), TMPDIR=str(temp),
                   PATH="/usr/bin:/bin", LANG="C", LC_ALL="C")
        self.sample_storage()
        self.validate_packet()
        check(self.owns_work() and not self.failed.is_set())
        if role == "child":
            check(self.children[0].returncode is None)
            self.verify_input("parent-waiting")
        else:
            self.verify_input("fixture-ready")
        pipe = asyncio.subprocess.PIPE
        spawn = asyncio.create_task(asyncio.create_subprocess_exec(
            str(self.root / "codex"), "app-server", "--stdio", "--strict-config",
            cwd=cwd, env=env, stdin=pipe, stdout=pipe, stderr=pipe,
            close_fds=True, start_new_session=True))
        try:
            process = await asyncio.shield(spawn)
        except asyncio.CancelledError:
            # A timeout during creation must still transfer ownership to cleanup.
            self.children.append(await spawn)
            raise
        except Exception:
            self.record("spawn")
            raise
        self.children.append(process)
        reader = asyncio.StreamReader(limit=1 << 20)
        self.readers.extend((asyncio.create_task(self.pump(process.stdout, STDOUT, reader)),
                             asyncio.create_task(self.pump(process.stderr, STDERR))))
        return reader, process.stdin

    async def guard(self):
        while not self.failed.is_set():
            self.sample_storage()
            await asyncio.sleep(0.05)
        check(False)

    async def drive(self, stack):
        self.work.mkdir(mode=0o700)
        self.work_fd = os.open(self.work, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        stack.callback(os.close, self.work_fd)
        self.validate_packet()
        check(not self.failed.is_set())
        for role in ROLES:
            (self.work / role).mkdir(mode=0o700)
        self.assignment = Assignment(stack, self.work / "child")
        self.sample_storage()
        trial = asyncio.create_task(exchange(self.connect, self.work, self.assignment))
        guard = asyncio.create_task(self.guard())
        try:
            done, _ = await asyncio.wait([trial, guard], timeout=TIMEOUT,
                                         return_when=asyncio.FIRST_COMPLETED)
            if not done:
                self.record("timeout")
            check(done == {trial})
            await trial
            check(len(self.children) == len(ROLES))
        finally:
            for task in (trial, guard):
                task.cancel()
            await asyncio.gather(trial, guard, return_exceptions=True)

    async def cleanup(self, joined):
        results = await asyncio.gather(*(shutdown(p) for p in self.children), return_exceptions=True)
        # gather preserves admission order. An exception leaves group exit unconfirmed.
        outcomes = [r if isinstance(r, Shutdown) else Shutdown.UNCONFIRMED for r in results]
        groups_gone = Shutdown.UNCONFIRMED not in outcomes
        failures = {role: state.value for role, state in zip(ROLES, outcomes)
                    if state is not Shutdown.CLEAN}
        if self.readers:
            _, pending = await asyncio.wait(self.readers, timeout=GRACE)
            for task in pending:
                task.cancel()
            await asyncio.gather(*self.readers, return_exceptions=True)
            if pending:
                failures["readers"] = "timeout"
        clean = not failures
        removed = False
        try:
            removable = groups_gone and self.owns_work()
        except OSError:
            removable = False
        if removable:
            try:
                self.sample_storage()
                # Hold the original file and directory until both groups are
                # gone. A peer can still change them after its turn ends.
                if joined:
                    self.verify_input("parent-completed")
            except (OSError, ValueError):
                clean = False
            try:
                check(self.owns_work())
                shutil.rmtree(self.work)
                removed = not os.path.lexists(self.work)
            except (OSError, ValueError):
                pass
        ok = joined and clean and removed and not self.failed.is_set()
        receipt = dict(outcome="transport-joined" if ok else "stopped",
                       processes=len(self.children), groupsGone=groups_gone, rootsRemoved=removed)
        if not ok:
            self.record("interrupted" if self.failed.is_set() else "cleanup")
            receipt["stopReason"] = self.reason
            receipt["lastVerified"] = self.assignment.last_verified if self.assignment else "none"
            if failures:
                receipt["cleanupFailures"] = failures
        return receipt


async def qualify(root, validate, stop=None):
    owner = Owner(root, validate, stop)
    stack = ExitStack()
    joined = False
    try:
        await owner.drive(stack)
        joined = True
    except Exception:
        owner.record("interrupted" if owner.failed.is_set() else "unknown")
    finally:
        cleanup = asyncio.create_task(owner.cleanup(joined))
        try:
            receipt = await asyncio.shield(cleanup)
        except asyncio.CancelledError:
            await cleanup
            raise
        finally:
            stack.close()
    return receipt
