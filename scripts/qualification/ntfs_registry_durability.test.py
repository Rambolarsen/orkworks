"""Windows local controls for the NTFS durability writer and reader."""

import asyncio
from contextlib import suppress
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import traceback
import unittest
from uuid import uuid4

import ntfs_registry_durability as fixture


def scratch_directory(prefix=fixture.ROOT_PREFIX):
    return tempfile.TemporaryDirectory(prefix=prefix, dir=fixture._Windows().temp_path())


@unittest.skipUnless(sys.platform == "win32", "requires native Windows NTFS")
class PublicationTests(unittest.TestCase):
    def run_cut(self, case, phase):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            if case != "first-use":
                parent.mkdir(parents=True)
            if case == "replacement":
                (parent / "registry.json").write_bytes(fixture.OLD)
            marker = asyncio.run(self.receive_and_cut(root, case, phase))
            self.assertEqual(marker["stage"]["sha256"], fixture.NEW_DIGEST)
            recovered = fixture.read_recovery(root)
            self.assertEqual(recovered["parent"], marker["parent"])
            self.assertEqual(recovered["lock"], marker["lock"])
            if case == "replacement":
                self.assertEqual(marker["prior"]["sha256"], fixture.OLD_DIGEST)
                self.assertNotEqual(marker["prior"]["fileId"], marker["stage"]["fileId"])
            else:
                self.assertIsNone(marker["prior"])
            if phase == "after-move":
                self.assertEqual(recovered["registry"], marker["stage"])
                self.assertIsNone(recovered["pending"])
            else:
                self.assertEqual(recovered["registry"], marker["prior"])
                self.assertEqual(recovered["pending"], marker["stage"])
                if case != "replacement":
                    self.assertIsNone(recovered["registry"])

    async def receive_and_cut(self, root, case, cut):
        nonce = uuid4().hex
        proc = await asyncio.create_subprocess_exec(
            sys.executable, "-B", __file__, "--worker", str(root), case, nonce,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            first_marker = None
            phases = ("before-move", "after-move") if cut == "after-move" else ("before-move",)
            for phase in phases:
                line = await asyncio.wait_for(proc.stdout.readline(), timeout=10)
                self.assertTrue(line.endswith(b"\n"), "writer did not emit a complete marker")
                marker = json.loads(line)
                self.assertEqual((marker["case"], marker["phase"], marker["nonce"]),
                                 (case, phase, nonce))
                if first_marker is None:
                    first_marker = marker
                else:
                    self.assertEqual(marker, {**first_marker, "phase": phase})
                with self.assertRaises(OSError) as locked:
                    fixture.read_recovery(root)
                self.assertEqual(locked.exception.winerror, 33)  # ERROR_LOCK_VIOLATION
                if phase != cut:
                    proc.stdin.write(f"continue {nonce}\n".encode("ascii"))
                    await asyncio.wait_for(proc.stdin.drain(), timeout=10)
            self.assertIsNone(proc.returncode, "writer exited before the parent cut")
            proc.kill()
            extra, _ = await asyncio.wait_for(proc.communicate(), timeout=10)
            self.assertEqual(proc.returncode, 1, "expected Windows subprocess termination")
            self.assertEqual(extra, b"", "unexpected output after the selected marker")
        finally:
            if proc.returncode is None:
                with suppress(ProcessLookupError):
                    proc.kill()
                await asyncio.wait_for(proc.communicate(), timeout=10)
        return marker

    def test_writer_error_has_a_distinct_exit_status(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            proc = subprocess.run(
                [sys.executable, "-B", __file__, "--worker", str(root), "initial", "bad nonce"],
                capture_output=True,
                timeout=10,
                creationflags=subprocess.CREATE_NO_WINDOW,
                check=False,
            )
            self.assertEqual(proc.returncode, 17, proc.stderr)
            self.assertEqual(proc.stdout, b"")
            self.assertIn(b"invalid fixture nonce", proc.stderr)

    def test_first_publication_before_move(self):
        self.run_cut("initial", "before-move")

    def test_first_publication_after_move(self):
        self.run_cut("initial", "after-move")

    def test_first_use_after_move(self):
        self.run_cut("first-use", "after-move")

    def test_replacement_before_move(self):
        self.run_cut("replacement", "before-move")

    def test_replacement_after_move(self):
        self.run_cut("replacement", "after-move")

    def test_reader_does_not_create_missing_lock_or_admit_unpinned_contents(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            parent.mkdir(parents=True)
            target = parent / "registry.json"
            target.write_bytes(fixture.OLD + b"\n")
            with self.assertRaises(FileNotFoundError):
                fixture.read_recovery(root)
            lock = parent / "registry.lock"
            self.assertFalse(lock.exists())
            lock.touch()
            with self.assertRaisesRegex(ValueError, "unpinned"):
                fixture.read_recovery(root)
            self.assertEqual(target.read_bytes(), fixture.OLD + b"\n")

    def test_replacement_stage_with_the_same_bytes_is_refused(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            parent.mkdir(parents=True)
            pending = parent / "registry.pending"

            def replace_stage(marker):
                self.assertEqual(marker["phase"], "before-move")
                pending.rename(parent / "displaced-stage")
                pending.write_bytes(fixture.NEW)

            with self.assertRaisesRegex(ValueError, "path changed"):
                fixture.publish(root, "initial", "synthetic-run", replace_stage)
            self.assertFalse((parent / "registry.json").exists())

    def test_fresh_reader_uses_a_read_only_lock_and_leaves_disk_untouched(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            parent.mkdir(parents=True)
            (parent / "registry.json").write_bytes(fixture.OLD)
            lock = parent / "registry.lock"
            lock.touch()
            lock.chmod(stat.S_IREAD)
            try:
                proc = subprocess.run(
                    [sys.executable, "-B", __file__, "--reader", str(root)],
                    capture_output=True,
                    text=True,
                    timeout=10,
                    creationflags=subprocess.CREATE_NO_WINDOW,
                    check=False,
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)
                self.assertEqual(json.loads(proc.stdout)["registry"]["sha256"],
                                 fixture.OLD_DIGEST)
            finally:
                lock.chmod(stat.S_IWRITE)

    def test_registry_parent_refuses_a_rename_before_lock_acquisition(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            parent.mkdir(parents=True)
            moved = root / "renamed"

            with fixture._parent(fixture._Windows(), root):
                with self.assertRaises(OSError) as error:
                    parent.rename(moved)
                self.assertEqual(error.exception.winerror, 32)  # ERROR_SHARING_VIOLATION
                self.assertFalse((parent / "registry.lock").exists())

            parent.rename(moved)
            self.assertTrue(moved.is_dir())

    def test_reader_refuses_reparse_registry_paths(self):
        registry_dir = Path("repository-identities") / "v1"
        entries = (
            registry_dir.parent, registry_dir, registry_dir / "registry.lock",
            registry_dir / "registry.json", registry_dir / "registry.pending",
        )
        for relative in entries:
            with self.subTest(path=relative), scratch_directory() as path:
                root = Path(path).resolve()
                parent = root / registry_dir
                parent.mkdir(parents=True)
                (parent / "registry.lock").touch()
                (parent / "registry.json").write_bytes(fixture.OLD)
                (parent / "registry.pending").write_bytes(fixture.NEW)

                entry = root / relative
                redirected = root / "redirected"
                entry.rename(redirected)
                os.symlink(redirected, entry, target_is_directory=redirected.is_dir())

                with self.assertRaisesRegex(ValueError, "normal one-link"):
                    fixture.read_recovery(root)
                self.assertTrue(entry.is_symlink())

    def test_reader_refuses_hard_linked_target(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            parent.mkdir(parents=True)
            (parent / "registry.lock").touch()
            target = parent / "registry.json"
            target.write_bytes(fixture.OLD)
            os.link(target, parent / "target-alias")
            with self.assertRaisesRegex(ValueError, "one-link"):
                fixture.read_recovery(root)

    def test_existing_stage_is_preserved_and_other_roots_are_rejected(self):
        with scratch_directory() as path:
            root = Path(path).resolve()
            parent = root / "repository-identities" / "v1"
            parent.mkdir(parents=True)
            pending = parent / "registry.pending"
            pending.write_bytes(b"prior stage")
            with self.assertRaises(FileExistsError):
                fixture.publish(root, "initial", "synthetic-run", lambda _: None)
            self.assertEqual(pending.read_bytes(), b"prior stage")
            self.assertFalse((parent / "registry.json").exists())
        with scratch_directory(prefix="other-") as path:
            with self.assertRaisesRegex(ValueError, "scratch"):
                fixture.publish(Path(path), "first-use", "synthetic-run", lambda _: None)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--reader":
        def refuse_writes(event, args):
            if event == "open" and args[2] & (os.O_WRONLY | os.O_RDWR | os.O_CREAT):
                raise RuntimeError("reader attempted a file write")

        sys.addaudithook(refuse_writes)
        print(json.dumps(fixture.read_recovery(Path(sys.argv[2]))))
        sys.exit(0)
    if len(sys.argv) == 5 and sys.argv[1] == "--worker":
        root, case, nonce = sys.argv[2:]

        def pause_at_marker(marker):
            print(json.dumps(marker), flush=True)
            if sys.stdin.readline() != f"continue {nonce}\n":
                raise RuntimeError("marker was not released by its parent")

        try:
            fixture.publish(Path(root), case, nonce, pause_at_marker)
        except BaseException:
            traceback.print_exc()
            sys.exit(17)
        sys.exit(0)
    unittest.main()
