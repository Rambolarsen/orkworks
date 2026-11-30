"""Windows local controls for the NTFS durability writer and reader."""

import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest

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
            proc = subprocess.run(
                [sys.executable, "-B", __file__, "--worker", str(root), case, phase],
                capture_output=True,
                text=True,
                timeout=10,
                creationflags=subprocess.CREATE_NO_WINDOW,
                check=False,
            )
            self.assertEqual(proc.returncode, 17, proc.stderr)
            marker = json.loads(proc.stdout)
            self.assertEqual((marker["case"], marker["phase"], marker["nonce"]),
                             (case, phase, "synthetic-run"))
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
        root, case, cut = sys.argv[2:]
        def exit_at_marker(marker):
            if marker["phase"] == cut:
                print(json.dumps(marker), flush=True)
                os._exit(17)
        fixture.publish(Path(root), case, "synthetic-run", exit_at_marker)
        raise RuntimeError("requested marker was not emitted")
    unittest.main()