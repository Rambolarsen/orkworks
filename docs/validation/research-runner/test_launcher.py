"""Admission and lifecycle tests use generated local Python stand-ins only."""
import asyncio
from hashlib import sha256
from io import StringIO
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import launcher
import owner

HERE = Path(__file__).resolve().parent
PEER = f"""#!{sys.executable} -I
import asyncio, os, sys
from pathlib import Path
sys.dont_write_bytecode = True
sys.path.insert(0, {str(HERE)!r})
from test_runner import Peers
assert sys.argv[1:] == ['app-server', '--stdio', '--strict-config']
assert 'ORK610_PRIVATE_SENTINEL' not in os.environ
assert os.getpid() == os.getpgrp()
cwd = Path.cwd()
home = Path(os.environ['CODEX_HOME'])
temp = Path(os.environ['TMPDIR'])
assert temp == cwd.parent / (cwd.name + '-tmp')
assert home == temp / 'codex'
assert home.resolve() == home and temp.resolve() == temp
assert home.stat().st_mode & 0o777 == temp.stat().st_mode & 0o777 == 0o700
assert Path.home() == cwd.parent / (cwd.name + '-user')
class Output:
    def write(self, data):
        sys.stdout.buffer.write(data)
        sys.stdout.buffer.flush()
    async def drain(self):
        sys.stdout.buffer.flush()
    def close(self):
        sys.stdout.buffer.flush()
    async def wait_closed(self):
        pass
async def serve():
    reader = asyncio.StreamReader()
    await asyncio.get_running_loop().connect_read_pipe(lambda: asyncio.StreamReaderProtocol(reader), sys.stdin.buffer)
    peers = Peers(None)
    peers.waiting.set()
    await peers.serve(cwd.name, home, cwd, reader, Output())
asyncio.run(serve())
"""


class PacketTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.binary = self.base / "fake"
        self.binary.write_text(PEER)
        self.root = self.base / "ork610-research.trial"
        for name, value in (("BINARY_SHA", sha256(PEER.encode()).hexdigest()),
                            ("STAGING", self.base), ("verify_host", lambda: None)):
            mock = patch.object(launcher, name, value)
            mock.start()
            self.addCleanup(mock.stop)
        self.digest = launcher.prepare(self.root, self.binary)

    def approve(self, digest=None):
        path = self.root / "approval.json"
        path.write_bytes(launcher.canonical(dict(decision="approve-once", packet=digest or self.digest)))
        path.chmod(0o400)

    def deny(self):
        with self.assertRaises((ValueError, OSError)):
            launcher.consume(self.root, self.digest)
        self.assertFalse((self.root / "spent").exists())

    def test_no_approval_or_wrong_decision(self):
        self.deny()
        self.approve("0" * 64)
        self.deny()

    def test_replay_and_parallel_claims(self):
        from concurrent.futures import ThreadPoolExecutor
        self.approve()
        def attempt(_):
            try:
                launcher.consume(self.root, self.digest)
                return 1
            except (OSError, ValueError):
                return 0
        with ThreadPoolExecutor(2) as pool:
            self.assertEqual(sum(pool.map(attempt, range(2))), 1)
        self.assertEqual(attempt(None), 0)

    def joined_receipt(self):
        return launcher.canonical(dict(packet=self.digest, outcome="transport-joined", processes=2,
                                       groupsGone=True, rootsRemoved=True))

    def test_full_gate_and_sanitized_receipt(self):
        with patch.object(owner, "exchange") as exchange:
            with self.assertRaises((ValueError, OSError)):
                launcher.execute(self.root, self.digest)
            exchange.assert_not_called()
        self.approve()
        self.assertEqual(launcher.execute(self.root, self.digest), "transport-joined")
        self.assertEqual((self.root / "receipt.json").read_bytes(), self.joined_receipt())
        with self.assertRaises(ValueError):
            launcher.execute(self.root, self.digest)

    def test_overdue_reader_stops_completed_packet_and_stays_spent(self):
        self.approve()
        pump = owner.Owner.pump
        async def stall_stderr(self, source, remaining, target=None):
            await pump(self, source, remaining, target)
            if target is None:
                await asyncio.Event().wait()
        with patch.object(owner.Owner, "pump", stall_stderr), patch.object(owner, "GRACE", 0.3):
            self.assertEqual(launcher.execute(self.root, self.digest), "stopped")
        expected = dict(packet=self.digest, outcome="stopped", processes=2, groupsGone=True,
                        rootsRemoved=True, stopReason="cleanup", lastVerified="parent-completed",
                        cleanupFailures={"readers": "timeout"})
        self.assertEqual((self.root / "receipt.json").read_bytes(), launcher.canonical(expected))
        with self.assertRaises(ValueError):
            launcher.execute(self.root, self.digest)

    def test_approval_rechecked_before_spawn(self):
        self.approve()
        async def change_decision(connect, root, assignment):
            (self.root / "approval.json").unlink()
            await connect("parent", root / "parent-tmp" / "codex", root / "parent")
        with patch.object(owner, "exchange", change_decision):
            self.assertEqual(launcher.execute(self.root, self.digest), "stopped")
        expected = dict(packet=self.digest, outcome="stopped", processes=0,
                        stopReason="validation", lastVerified="fixture-ready", groupsGone=True, rootsRemoved=True)
        self.assertEqual((self.root / "receipt.json").read_bytes(), launcher.canonical(expected))

    def test_supervisor_stop_records_cleanup(self):
        self.approve()
        handles = {}
        def register(loop, sig, callback):
            handles[sig] = callback
        async def interrupt(*unused):
            handles[launcher.signal.SIGTERM]()
            await asyncio.sleep(5)
        with patch.object(asyncio.SelectorEventLoop, "add_signal_handler", register), \
             patch.object(asyncio.SelectorEventLoop, "remove_signal_handler"), \
             patch.object(owner, "exchange", interrupt):
            self.assertEqual(launcher.execute(self.root, self.digest), "stopped")
        expected = dict(packet=self.digest, outcome="stopped", processes=0,
                        stopReason="interrupted", lastVerified="fixture-ready", groupsGone=True, rootsRemoved=True)
        self.assertEqual((self.root / "receipt.json").read_bytes(), launcher.canonical(expected))

    def test_expired(self):
        self.approve()
        with patch("launcher.time.time", return_value=2**40):
            self.deny()

    def test_ambient_project_and_nested_roots(self):
        nested = self.base / "checkout"
        nested.mkdir()
        for target in (nested / self.root.name, self.base / "other"):
            with self.assertRaises(ValueError):
                launcher.prepare(target, self.binary)
            self.assertFalse(target.exists())
        self.approve()
        for name in (".git", ".codex", "AGENTS.md", "AGENTS.override.md"):
            marker = self.base / name
            marker.touch()
            self.deny()
            marker.unlink()

    def test_failed_attempt_stays_spent(self):
        self.approve()
        with patch.object(owner, "exchange", side_effect=ValueError("never retained")):
            self.assertEqual(launcher.execute(self.root, self.digest), "stopped")
        self.assertTrue((self.root / "spent").is_file())
        self.assertNotIn(b"never retained", (self.root / "receipt.json").read_bytes())
        with self.assertRaises(ValueError):
            launcher.execute(self.root, self.digest)

    def assert_launcher_stopped(self):
        args = ["launcher.py", "run", str(self.root), self.digest]
        with patch.object(sys, "argv", args), patch.object(sys, "stdout", StringIO()) as output, \
             patch.object(sys, "stderr", StringIO()) as errors:
            previous = os.umask(0o077)
            try:
                self.assertEqual(launcher.main(), 1)
            finally:
                os.umask(previous)
        self.assertEqual(output.getvalue(), "stopped\n")
        self.assertEqual(errors.getvalue(), "")

    def assert_spent_without_receipt(self):
        self.assertEqual((self.root / "spent").read_bytes(), self.digest.encode("ascii"))
        self.assertFalse((self.root / "receipt.json").exists())
        self.assertFalse((self.root / "work").exists())
        with patch.object(launcher, "supervise") as supervise:
            with self.assertRaises(ValueError):
                launcher.execute(self.root, self.digest)
            supervise.assert_not_called()

    def test_spent_sync_failure_blocks_start_and_replay(self):
        self.approve()
        with patch.object(launcher.os, "fsync", side_effect=OSError("sync failed")) as sync, \
             patch.object(launcher, "supervise") as supervise:
            self.assert_launcher_stopped()
            sync.assert_called_once()
            supervise.assert_not_called()
        self.assert_spent_without_receipt()

    def test_lost_receipt_after_clean_exchange_blocks_replay(self):
        self.approve()
        create = launcher.create

        def fail_receipt(path, data):
            if path == self.root / "receipt.json":
                raise OSError("receipt unavailable")
            create(path, data)

        with patch.object(launcher, "create", side_effect=fail_receipt) as write:
            self.assert_launcher_stopped()
            write.assert_called_with(self.root / "receipt.json", self.joined_receipt())
        self.assert_spent_without_receipt()

    def test_unsafe_root(self):
        self.approve()
        self.root.chmod(0o755)
        self.deny()

    def test_drift_and_aliases(self):
        self.approve()
        extra = self.root / "extra"
        extra.touch()
        self.deny()
        extra.unlink()
        for name in ("launcher.py", "owner.py", "runner.py", "codex", "approval.json", "seal.json"):
            path = self.root / name
            other = self.base / name
            path.rename(other)
            path.symlink_to(other)
            self.deny()
            path.unlink()
            os.link(other, path)
            self.deny()
            path.unlink()
            path.write_bytes(b"altered")
            path.chmod(other.stat().st_mode)
            self.deny()
            path.unlink()
            other.rename(path)


class ProcessTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.exe = self.root / "codex"
        self.exe.write_text(PEER)
        self.exe.chmod(0o500)

    async def test_two_real_stdio_peers(self):
        with patch.dict(os.environ, ORK610_PRIVATE_SENTINEL="never-forward"):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="transport-joined", processes=2,
                                      groupsGone=True, rootsRemoved=True))
        self.assertEqual(list(self.root.iterdir()), [self.exe])

    async def test_failed_peers_distinguish_exit_and_signal_without_raw_status(self):
        self.exe.chmod(0o700)
        self.exe.write_text(PEER + """
import signal
os.write(2, b'private failure detail')
if cwd.name == 'parent':
    sys.exit(73)
os.kill(os.getpid(), signal.SIGTERM)
""")
        result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="stopped", processes=2, groupsGone=True,
                                      rootsRemoved=True, stopReason="cleanup", lastVerified="parent-completed",
                                      cleanupFailures={"parent": "nonzero-exit", "child": "signal-exit"}))

    async def test_forced_shutdown_after_clean_output_still_stops(self):
        self.exe.chmod(0o700)
        self.exe.write_text(PEER + """
if cwd.name == 'child':
    import signal, time
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    os.close(1)
    time.sleep(60)
""")
        with patch.object(owner, "GRACE", 0.3):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="stopped", processes=2, groupsGone=True,
                                      rootsRemoved=True, stopReason="cleanup", lastVerified="parent-completed",
                                      cleanupFailures={"child": "forced-shutdown"}))
        self.assertFalse((self.root / "work").exists())

    async def test_same_bytes_substituted_during_shutdown_do_not_join(self):
        shutdown = owner.shutdown
        challenge = self.root / "work/child/challenge.txt"
        async def replace(process):
            done = await shutdown(process)
            path = challenge.with_name("other")
            path.write_bytes(challenge.read_bytes())
            path.replace(challenge)
            return done
        with patch.object(owner, "shutdown", replace):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="stopped", processes=2, stopReason="assignment",
                                      lastVerified="parent-completed", groupsGone=True, rootsRemoved=True))

    async def test_changed_input_at_child_admission_never_starts_child(self):
        calls = 0
        def validate():
            nonlocal calls
            calls += 1
            if calls == 3:
                (self.root / "work/child/challenge.txt").write_bytes(b"changed")
        result = await owner.qualify(self.root, validate)
        self.assertEqual(calls, 3)
        self.assertEqual(result, dict(outcome="stopped", processes=1, stopReason="assignment",
                                      lastVerified="parent-waiting", groupsGone=True, rootsRemoved=True,
                                      cleanupFailures={"parent": "nonzero-exit"}))

    async def test_never_remove_preexisting_work(self):
        work = self.root / "work"
        work.mkdir()
        (work / "other").touch()
        result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result["processes"], 0)
        self.assertFalse(result["rootsRemoved"])
        self.assertTrue((work / "other").exists())

    async def test_replaced_work_is_preserved(self):
        work = self.root / "work"
        def replace():
            work.rename(self.root / "old")
            work.mkdir()
            raise ValueError("replaced")
        result = await owner.qualify(self.root, replace)
        self.assertFalse(result["rootsRemoved"])
        self.assertTrue(work.exists())

    async def test_failed_admission_before_spawn(self):
        def drift():
            raise ValueError("changed")
        result = await owner.qualify(self.root, drift)
        self.assertEqual(result["processes"], 0)
        self.assertEqual(result["outcome"], "stopped")
        self.assertTrue(result["rootsRemoved"])

    async def test_cleanup_does_not_replace_unknown_failure(self):
        cleanup = owner.Owner.cleanup
        async def late_link(process_owner, joined):
            (process_owner.work / "private-link").symlink_to(self.exe)
            return await cleanup(process_owner, joined)
        async def fail(connect, work, assignment):
            raise RuntimeError("private detail")
        with patch.object(owner.Owner, "cleanup", late_link), patch.object(owner, "exchange", fail):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="stopped", processes=0,
                                      stopReason="unknown", lastVerified="fixture-ready",
                                      groupsGone=True, rootsRemoved=True))

    async def test_missing_executable(self):
        self.exe.unlink()
        result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result["stopReason"], "spawn")
        self.assertEqual(result["outcome"], "stopped")
        self.assertTrue(result["groupsGone"])

    async def test_stderr_budget(self):
        with patch.object(owner, "STDERR", 32):
            self.exe.chmod(0o700)
            self.exe.write_text(PEER.replace("import asyncio, os, sys",
                                             "import asyncio, os, sys; os.write(2, b'x'*256)"))
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result["stopReason"], "output")
        self.assertEqual(result["outcome"], "stopped")
        self.assertTrue(result["groupsGone"])

    async def test_helper_link_stops_parent_without_disclosing_path(self):
        self.exe.chmod(0o700)
        self.exe.write_text(PEER.replace("class Output:", """
helpers = home / "tmp" / "arg0-macos" / "private-sentinel"
helpers.mkdir(parents=True)
(helpers / "apply_patch").symlink_to(Path(sys.argv[0]).resolve())
sys.stdin.buffer.read()
sys.exit(0)
class Output:"""))
        with patch.object(owner, "TIMEOUT", 4):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="stopped", processes=1,
                                      stopReason="storage-symlink", lastVerified="fixture-ready",
                                      groupsGone=True, rootsRemoved=True))
        self.assertEqual(list(self.root.iterdir()), [self.exe])

    async def test_storage_limit(self):
        with patch.object(owner, "STORAGE", 16):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result["stopReason"], "storage")
        self.assertEqual(result["outcome"], "stopped")
        self.assertTrue(result["rootsRemoved"])

    async def test_timeout_and_cancellation(self):
        self.exe.chmod(0o700)
        self.exe.write_text(f"#!{sys.executable} -I\nimport signal,time\nsignal.signal(signal.SIGTERM,signal.SIG_IGN)\ntime.sleep(60)\n")
        with patch.object(owner, "GRACE", 0.15), patch.object(owner, "TIMEOUT", 0.6):
            result = await asyncio.wait_for(owner.qualify(self.root, lambda: None), 5)
            self.assertEqual(result["processes"], 1)
            self.assertEqual(result["outcome"], "stopped")
            self.assertEqual(result["stopReason"], "timeout")
            self.assertEqual(result["lastVerified"], "fixture-ready")
            self.assertEqual(result["cleanupFailures"], {"parent": "forced-shutdown"})
            self.assertTrue(result["groupsGone"] and result["rootsRemoved"])
            task = asyncio.create_task(owner.qualify(self.root, lambda: None))
            await asyncio.sleep(0.2)
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task
            self.assertEqual(list(self.root.iterdir()), [self.exe])

    async def test_drift_before_second_process(self):
        calls = 0
        def validate():
            nonlocal calls
            calls += 1
            if calls == 3:
                raise ValueError("child admission denied")
        result = await owner.qualify(self.root, validate)
        self.assertEqual(calls, 3)
        self.assertEqual(result, dict(outcome="stopped", processes=1,
                                      stopReason="validation", lastVerified="parent-waiting",
                                      groupsGone=True, rootsRemoved=True,
                                      cleanupFailures={"parent": "nonzero-exit"}))

    async def test_uncertain_group_preserves_root(self):
        with patch.object(owner, "gone", return_value=False), patch.object(owner, "GRACE", 0.01), \
             patch.object(owner.os, "killpg"):
            result = await owner.qualify(self.root, lambda: None)
        self.assertFalse(result["groupsGone"] or result["rootsRemoved"])
        self.assertEqual(result["stopReason"], "cleanup")
        self.assertEqual(result["cleanupFailures"], {"parent": "group-unconfirmed",
                                                    "child": "group-unconfirmed"})
        self.assertEqual(result["outcome"], "stopped")
        self.assertTrue((self.root / "work").is_dir())

    async def test_group_check_error_preserves_root_without_exception_detail(self):
        with patch.object(owner, "gone", side_effect=PermissionError("private failure detail")):
            result = await owner.qualify(self.root, lambda: None)
        self.assertEqual(result, dict(outcome="stopped", processes=2, groupsGone=False,
                                      rootsRemoved=False, stopReason="cleanup", lastVerified="parent-completed",
                                      cleanupFailures={"parent": "group-unconfirmed", "child": "group-unconfirmed"}))
        self.assertTrue((self.root / "work").is_dir())
