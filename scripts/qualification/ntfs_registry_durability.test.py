"""Windows local controls for the NTFS durability writer and reader."""

import asyncio
from contextlib import contextmanager, suppress
from dataclasses import replace
import json
import os
from pathlib import Path
import stat
from struct import pack, unpack_from
import subprocess
import sys
import tempfile
import traceback
import unittest
from unittest.mock import patch
from uuid import uuid4

import ntfs_registry_durability as fixture
from ntfs_registry_durability_acl import DACL_PRESENT_AND_PROTECTED, FILE_ALL_ACCESS, owner_only


@contextmanager
def scratch_directory():
    # The local runner uses an owned checkout with reviewed ancestor custody.
    # Both processes receive the same explicit scratch base and identity.
    checkout = Path(__file__).resolve().parents[2]
    with tempfile.TemporaryDirectory(prefix=".orkworks-2376-anchor-", dir=checkout) as path:
        anchor = Path(path).resolve()
        base = anchor / (fixture.ROOT_PREFIX + uuid4().hex)
        yield fixture.create_base(anchor, base)


def base_arguments(scratch):
    return (str(scratch.anchor), str(scratch.path), scratch.volume, scratch.file_id,
            json.dumps(scratch.ancestor_ids))


def received_base(args):
    anchor, root, volume, file_id, ancestors = args
    return fixture.ScratchBase(Path(anchor), Path(root), volume, file_id,
                               tuple(json.loads(ancestors)))


def create_registry_directory(scratch):
    api = fixture._Windows()
    with fixture._parent(api, scratch, first_use=True) as (parent, _):
        return parent


def private_file(path, data=b""):
    api = fixture._Windows()
    with api.open(path, fixture.GENERIC_WRITE, fixture.CREATE_NEW, private=True) as handle:
        if data:
            fixture._write_all(api, handle, data)


def extra_allow_entry(path):
    # A disposable negative control. Administrators are outside the ordinary
    # actor model, but this profile still refuses an additional explicit ACE.
    result = subprocess.run(
        ["icacls.exe", str(path), "/grant", "*S-1-5-32-544:(R)"],
        capture_output=True, timeout=10, check=False,
    )
    if result.returncode:
        raise OSError("could not set up the extra-ACE fixture")


@contextmanager
def guarded_reader():
    api = fixture._Windows()
    create_file = api.create
    read_access = fixture.GENERIC_READ | fixture.READ_ATTRIBUTES | fixture.READ_CONTROL

    def read_only_open(name, access, share, security, disposition, flags, template):
        if access & ~read_access or security is not None or disposition != fixture.OPEN_EXISTING:
            raise AssertionError("reader attempted a writable or creating native open")
        return create_file(name, access, share, security, disposition, flags, template)

    def refuse_mutation(*args):
        raise AssertionError("reader attempted a native mutation")

    api.create = read_only_open
    api.write = api.flush = api.create_directory = api.move = refuse_mutation
    with patch.object(fixture, "_Windows", return_value=api):
        yield


class MarkerTests(unittest.TestCase):
    volume = "1234567890abcdef"
    nonce = "test-run"
    case = "replacement"

    def identity(self, suffix):
        return {"volume": self.volume, "fileId": f"{suffix:032x}"}

    def setUp(self):
        parent = self.identity(2)
        self.marker = {
            "case": self.case, "phase": "before-move", "nonce": self.nonce,
            "parent": parent, "directories": [self.identity(1), parent],
            "lock": self.identity(3),
            "prior": {**self.identity(4), "sha256": fixture.OLD_DIGEST},
            "stage": {**self.identity(5), "sha256": fixture.NEW_DIGEST},
        }

    def decode(self, marker=None, *, line=None, previous=None):
        if line is None:
            line = json.dumps(self.marker if marker is None else marker).encode("ascii") + b"\n"
        return fixture.read_marker(line, volume=self.volume, case=self.case,
                                   nonce=self.nonce, previous=previous)

    def test_accepts_both_phases_with_the_same_witnesses(self):
        first = self.decode()
        after = {**self.marker, "phase": "after-move"}
        self.assertEqual(first, self.marker)
        self.assertEqual(self.decode(after, previous=first), after)

    def test_rejects_malformed_or_ambiguous_frames(self):
        encoded = json.dumps(self.marker).encode("ascii")
        for line in (
            encoded,
            encoded + b"\n\n",
            encoded + b" " * 16384 + b"\n",
            b"\xff\n",
            b"[]\n",
            b"{\n",
            b"[" * 2000 + b"]" * 2000 + b"\n",
            b'{"nonce":"different",' + encoded[1:] + b"\n",
            encoded.replace(b'"volume":', b'"volume":"other","volume":', 1) + b"\n",
        ):
            with self.subTest(length=len(line)), self.assertRaises(ValueError):
                self.decode(line=line)

    def test_rejects_mismatched_run_or_identity(self):
        for mutation in (
            {"case": "first-use"},
            {"nonce": "other"},
            {"extra": True},
            {"parent": self.identity(6)},
            {"directories": [self.marker["parent"]] * 2},
            {"directories": [self.identity(1), None]},
            {"lock": {**self.identity(3), "volume": "0000000000000001"}},
            {"lock": self.identity(0)},
            {"lock": {**self.identity(3), "fileId": 3}},
            {"stage": {**self.marker["stage"], "sha256": fixture.OLD_DIGEST}},
            {"stage": {**self.marker["stage"], "fileId": self.marker["prior"]["fileId"]}},
            {"prior": None},
        ):
            with self.subTest(fields=tuple(mutation)), self.assertRaises(ValueError):
                self.decode({**self.marker, **mutation})

    def test_rejects_out_of_order_repeated_or_changed_markers(self):
        after = {**self.marker, "phase": "after-move"}
        for marker, previous in (
            (after, None),
            (self.marker, self.marker),
            (after, after),
            ({**after, "lock": self.identity(6)}, self.marker),
        ):
            with self.subTest(phase=marker["phase"]), self.assertRaises(ValueError):
                self.decode(marker, previous=previous)


class AclShapeTests(unittest.TestCase):
    def test_only_the_exact_owner_only_shape_is_admitted(self):
        sid = bytes.fromhex("010100000000000512000000")
        other = bytes.fromhex("010100000000000513000000")
        ace = pack("<BBHI", 0, 0, 8 + len(sid), FILE_ALL_ACCESS) + sid
        acl = pack("<BBHHH", 2, 0, 8 + len(ace), 1, 0) + ace
        control = DACL_PRESENT_AND_PROTECTED
        self.assertTrue(owner_only(sid, sid, control, acl))
        for owner, flags, entries in (
            (other, control, acl),
            (sid, control, None),
            (sid, control, pack("<BBHHH", 2, 0, 8, 0, 0)),
            (sid, control, acl[:-1]),
            (sid, control, pack("<BBHHH", 2, 0, len(acl) + 1, 1, 0) + ace + b"x"),
            (sid, 4, acl),
        ):
            with self.subTest(owner_matches=owner == sid, flags=flags,
                              size=None if entries is None else len(entries)):
                self.assertFalse(owner_only(sid, owner, flags, entries))


@unittest.skipUnless(sys.platform == "win32", "requires native Windows NTFS")
class PublicationTests(unittest.TestCase):
    def run_cut(self, case, phase):
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            if case != "first-use":
                create_registry_directory(scratch)
            if case == "replacement":
                private_file(parent / "registry.json", fixture.OLD)
            marker = asyncio.run(self.receive_and_cut(scratch, case, phase))
            self.assertEqual(marker["stage"]["sha256"], fixture.NEW_DIGEST)
            recovered = fixture.read_recovery(scratch, marker)
            self.assertEqual(recovered["parent"], marker["parent"])
            self.assertEqual(recovered["directories"], marker["directories"])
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

    async def receive_and_cut(self, scratch, case, cut):
        nonce = uuid4().hex
        proc = await asyncio.create_subprocess_exec(
            sys.executable, "-B", __file__, "--worker", *base_arguments(scratch), case, nonce,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            limit=fixture.MAX_MARKER_BYTES,
            creationflags=subprocess.CREATE_NO_WINDOW,
        )
        try:
            marker = None
            phases = ("before-move", "after-move") if cut == "after-move" else ("before-move",)
            for phase in phases:
                line = await asyncio.wait_for(proc.stdout.readline(), timeout=10)
                marker = fixture.read_marker(line, volume=scratch.volume, case=case,
                                             nonce=nonce, previous=marker)
                self.assertEqual(marker["phase"], phase)
                with self.assertRaises(OSError) as locked:
                    fixture.read_recovery(scratch, marker)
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

    def test_run_refuses_a_false_lock_witness_before_releasing_the_writer(self):
        with scratch_directory() as scratch:
            parent = create_registry_directory(scratch)
            read_marker = fixture.read_marker

            def substitute_lock(line, **expectations):
                marker = json.loads(line)
                marker["lock"]["fileId"] = "ff" * 16
                line = json.dumps(marker).encode("ascii") + b"\n"
                return read_marker(line, **expectations)

            with (patch.object(fixture, "read_marker", side_effect=substitute_lock),
                  self.assertRaisesRegex(ValueError, "recovery lock identity changed")):
                asyncio.run(self.receive_and_cut(scratch, "initial", "after-move"))
            self.assertFalse((parent / "registry.json").exists())

    def test_writer_error_has_a_distinct_exit_status(self):
        with scratch_directory() as scratch:
            root = scratch.path
            proc = subprocess.run(
                [sys.executable, "-B", __file__, "--worker", *base_arguments(scratch), "initial", "bad nonce"],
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
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            target = parent / "registry.json"
            private_file(target, fixture.OLD + b"\n")
            with self.assertRaises(FileNotFoundError):
                fixture.read_recovery(scratch)
            lock = parent / "registry.lock"
            self.assertFalse(lock.exists())
            private_file(lock)
            with self.assertRaisesRegex(ValueError, "unpinned"):
                fixture.read_recovery(scratch)
            self.assertEqual(target.read_bytes(), fixture.OLD + b"\n")

    def test_replacement_stage_with_the_same_bytes_is_refused(self):
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            pending = parent / "registry.pending"

            def replace_stage(marker):
                self.assertEqual(marker["phase"], "before-move")
                pending.rename(parent / "displaced-stage")
                private_file(pending, fixture.NEW)

            with self.assertRaisesRegex(ValueError, "path changed"):
                fixture.publish(scratch, "initial", "synthetic-run", replace_stage)
            self.assertFalse((parent / "registry.json").exists())

    def test_fresh_reader_uses_a_read_only_lock_and_leaves_disk_untouched(self):
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            private_file(parent / "registry.json", fixture.OLD)
            lock = parent / "registry.lock"
            private_file(lock)
            lock.chmod(stat.S_IREAD)
            try:
                proc = subprocess.run(
                    [sys.executable, "-B", __file__, "--reader", *base_arguments(scratch)],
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
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            moved = root / "renamed"

            with fixture._parent(fixture._Windows(), scratch):
                for directory in (parent, parent.parent):
                    with self.subTest(directory=directory.name):
                        with self.assertRaises(OSError) as error:
                            directory.rename(moved)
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
            with self.subTest(path=relative), scratch_directory() as scratch:
                root = scratch.path
                parent = root / registry_dir
                create_registry_directory(scratch)
                private_file(parent / "registry.lock")
                private_file(parent / "registry.json", fixture.OLD)
                private_file(parent / "registry.pending", fixture.NEW)

                entry = root / relative
                redirected = root / "redirected"
                entry.rename(redirected)
                os.symlink(redirected, entry, target_is_directory=redirected.is_dir())

                with self.assertRaisesRegex(ValueError, "normal one-link"):
                    fixture.read_recovery(scratch)
                self.assertTrue(entry.is_symlink())

    def test_writer_refuses_a_redirected_registry_ancestor_before_creating_records(self):
        with scratch_directory() as scratch:
            redirected = scratch.path / "redirected"
            redirected.mkdir()
            (redirected / "v1").mkdir()
            link = scratch.path / "repository-identities"
            os.symlink(redirected, link, target_is_directory=True)

            with self.assertRaisesRegex(ValueError, "normal one-link"):
                fixture.publish(scratch, "initial", "synthetic-run",
                                lambda _: self.fail("writer emitted a marker"))
            self.assertEqual(list((redirected / "v1").iterdir()), [])

    def test_writer_refuses_a_changed_scratch_binding(self):
        with scratch_directory() as scratch:
            for invalid, message in (
                (replace(scratch, file_id="00" * 16), "scratch identity changed"),
                (replace(scratch, ancestor_ids=()), "scratch ancestor identity changed"),
            ):
                with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                    fixture.publish(invalid, "first-use", "synthetic-run",
                                    lambda _: self.fail("writer emitted a marker"))
            self.assertEqual(list(scratch.path.iterdir()), [])

    def test_reader_rejects_valid_bytes_with_an_unqualified_acl(self):
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            private_file(parent / "registry.lock")
            target = parent / "registry.json"
            target.write_bytes(fixture.OLD)

            with guarded_reader(), self.assertRaisesRegex(ValueError, "owner-only"):
                fixture.read_recovery(scratch)
            self.assertEqual(target.read_bytes(), fixture.OLD)

    def test_recovery_refuses_a_replaced_intermediate_directory(self):
        with scratch_directory() as scratch:
            parent = create_registry_directory(scratch)
            markers = []
            fixture.publish(scratch, "initial", "synthetic-run", markers.append)
            displaced = scratch.path / "displaced"
            parent.parent.rename(displaced)
            fixture._Windows().mkdir(parent.parent)
            (displaced / "v1").rename(parent)

            with guarded_reader(), self.assertRaisesRegex(ValueError, "recovery directory identity changed"):
                fixture.read_recovery(scratch, markers[-1])
            self.assertEqual((parent / "registry.json").read_bytes(), fixture.NEW)

    def test_recovery_rejects_null_directory_or_lock_witnesses(self):
        with scratch_directory() as scratch:
            create_registry_directory(scratch)
            markers = []
            fixture.publish(scratch, "initial", "synthetic-run", markers.append)
            for field in ("directories", "lock"):
                incomplete = {**markers[-1], field: None}
                with (self.subTest(field=field), guarded_reader(),
                      self.assertRaisesRegex(ValueError, "incomplete recovery marker")):
                    fixture.read_recovery(scratch, incomplete)

    def test_reader_rejects_python_default_protected_multi_entry_directory(self):
        with scratch_directory() as scratch:
            default_base = scratch.anchor / (fixture.ROOT_PREFIX + uuid4().hex)
            os.mkdir(default_base, mode=0o700)
            api = fixture._Windows()

            def observe_base():
                with api.open(default_base, fixture.GENERIC_READ, directory=True) as handle:
                    return api.identity(handle), api.acl.descriptor_parts(handle)

            identity, descriptor = observe_base()
            _, control, acl = descriptor
            self.assertEqual(control & DACL_PRESENT_AND_PROTECTED, DACL_PRESENT_AND_PROTECTED)
            self.assertIsNotNone(acl)
            self.assertGreater(unpack_from("<H", acl, 4)[0], 1)
            default_scratch = replace(scratch, path=default_base, file_id=identity["fileId"])

            with guarded_reader(), self.assertRaisesRegex(ValueError, "owner-only"):
                fixture.read_recovery(default_scratch)
            self.assertEqual(observe_base(), (identity, descriptor))
            self.assertEqual(list(default_base.iterdir()), [])

    def test_reader_rejects_an_additional_allow_entry(self):
        with scratch_directory() as scratch:
            parent = create_registry_directory(scratch)
            private_file(parent / "registry.lock")
            target = parent / "registry.json"
            private_file(target, fixture.OLD)
            extra_allow_entry(target)

            with guarded_reader(), self.assertRaisesRegex(ValueError, "owner-only"):
                fixture.read_recovery(scratch)
            self.assertEqual(target.read_bytes(), fixture.OLD)

    def test_stage_acl_mismatch_before_move_preserves_the_old_target(self):
        with scratch_directory() as scratch:
            parent = create_registry_directory(scratch)
            target = parent / "registry.json"
            pending = parent / "registry.pending"
            private_file(target, fixture.OLD)
            phases = []

            def alter_stage(marker):
                phases.append(marker["phase"])
                extra_allow_entry(pending)

            with self.assertRaisesRegex(ValueError, "owner-only"):
                fixture.publish(scratch, "replacement", "synthetic-run", alter_stage)
            self.assertEqual(phases, ["before-move"])
            self.assertEqual(target.read_bytes(), fixture.OLD)
            self.assertEqual(pending.read_bytes(), fixture.NEW)

    def test_target_acl_mismatch_after_move_is_unconfirmed(self):
        with scratch_directory() as scratch:
            parent = create_registry_directory(scratch)
            target = parent / "registry.json"
            api = fixture._Windows()
            native_move = api.move
            phases = []

            def move_and_alter(*args):
                result = native_move(*args)
                if result:
                    extra_allow_entry(target)
                return result

            with (patch.object(api, "move", side_effect=move_and_alter),
                  patch.object(fixture, "_Windows", return_value=api),
                  self.assertRaisesRegex(ValueError, "publication unconfirmed")):
                fixture.publish(scratch, "initial", "synthetic-run",
                                lambda marker: phases.append(marker["phase"]))
            self.assertEqual(phases, ["before-move"])
            self.assertEqual(target.read_bytes(), fixture.NEW)
            self.assertFalse((parent / "registry.pending").exists())

    def test_reader_refuses_hard_linked_target(self):
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            private_file(parent / "registry.lock")
            target = parent / "registry.json"
            private_file(target, fixture.OLD)
            os.link(target, parent / "target-alias")
            with self.assertRaisesRegex(ValueError, "one-link"):
                fixture.read_recovery(scratch)

    def test_existing_stage_is_preserved_and_other_roots_are_rejected(self):
        with scratch_directory() as scratch:
            root = scratch.path
            parent = root / "repository-identities" / "v1"
            create_registry_directory(scratch)
            pending = parent / "registry.pending"
            private_file(pending, b"prior stage")
            with self.assertRaises(FileExistsError):
                fixture.publish(scratch, "initial", "synthetic-run", lambda _: None)
            self.assertEqual(pending.read_bytes(), b"prior stage")
            self.assertFalse((parent / "registry.json").exists())
        with scratch_directory() as scratch:
            invalid = replace(scratch, path=scratch.anchor / "other")
            with self.assertRaisesRegex(ValueError, "scratch"):
                fixture.publish(invalid, "first-use", "synthetic-run", lambda _: None)


if __name__ == "__main__":
    if len(sys.argv) == 7 and sys.argv[1] == "--reader":
        def refuse_writes(event, args):
            if event == "open" and args[2] & (os.O_WRONLY | os.O_RDWR | os.O_CREAT):
                raise RuntimeError("reader attempted a file write")

        sys.addaudithook(refuse_writes)
        with guarded_reader():
            recovery = fixture.read_recovery(received_base(sys.argv[2:]))
        print(json.dumps(recovery))
        sys.exit(0)
    if len(sys.argv) == 9 and sys.argv[1] == "--worker":
        scratch = received_base(sys.argv[2:7])
        case, nonce = sys.argv[7:]

        def pause_at_marker(marker):
            print(json.dumps(marker), flush=True)
            if sys.stdin.readline() != f"continue {nonce}\n":
                raise RuntimeError("marker was not released by its parent")

        try:
            fixture.publish(scratch, case, nonce, pause_at_marker)
        except BaseException:
            traceback.print_exc()
            sys.exit(17)
        sys.exit(0)
    unittest.main()
