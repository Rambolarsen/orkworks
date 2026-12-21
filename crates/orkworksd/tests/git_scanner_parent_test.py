"""Run the selected parent against a disposable layout, never installed data."""
import hashlib
import fcntl
import resource
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
import tempfile
import unittest

from git_scanner_test import build, MANIFEST, MODE


def code_hash(worker):
    info = subprocess.check_output(["/usr/bin/codesign", "-dvvv", worker],
                                   stderr=subprocess.STDOUT, text=True)
    pin, = [line.removeprefix("CDHash=") for line in info.splitlines()
            if line.startswith("CDHash=")]
    if "Hash type=sha256 " not in info or len(pin) != 40 or len(bytes.fromhex(pin)) != 20:
        raise ValueError("expected a SHA-256 code directory")
    return pin


def compile_parent(digest, cdhash, include_sidecar):
    env = dict(os.environ, ORKWORKS_GIT_SCANNER_SHA256=digest)
    env.pop("ORKWORKS_GIT_SCANNER_CDHASH", None)
    if cdhash is not None:
        env["ORKWORKS_GIT_SCANNER_CDHASH"] = cdhash
    output = subprocess.check_output([
        "cargo", "build", "--locked", "--profile", "scanner-qualification",
        "--manifest-path", str(MANIFEST),
        "--features", "pinned-git-scanner", *(["--bin", "orkworksd"] if include_sidecar else []),
        "--example", "git_scanner_parent", "--message-format=json-render-diagnostics",
    ], env=env, text=True)
    binaries = {}
    for line in output.splitlines():
        event = json.loads(line)
        if event["reason"] == "compiler-artifact" and event.get("executable"):
            binaries[event["target"]["name"]] = Path(event["executable"])
    return binaries


@unittest.skipUnless(sys.platform == "darwin", "macOS qualification build")
class PinnedParent(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        _, cls.worker = build()
        cls.digest = hashlib.sha256(cls.worker.read_bytes()).hexdigest()
        cls.cdhash = code_hash(cls.worker)
        binaries = compile_parent(cls.digest, cls.cdhash, include_sidecar=True)
        temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temp.cleanup)
        cls.parent = Path(temp.name) / "original"
        shutil.copy2(binaries["git_scanner_parent"], cls.parent)
        cls.sidecar = binaries["orkworksd"]

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.helpers = self.root / "Trial ø.app/Contents/Helpers"
        self.binary = self.helpers / "OrkWorksSidecar.app/Contents/MacOS/orkworksd"
        self.binary.parent.mkdir(parents=True)
        self.scanner = self.helpers / "OrkWorksGitScanner"
        self.repo = self.root / "work tree"
        self.env = dict(HOME=str(self.root), PATH=os.defpath, GIT_CONFIG_NOSYSTEM="1")
        subprocess.run(["git", "init", "-q", self.repo], check=True, env=self.env)
        (self.repo / "change").write_text("synthetic\n", encoding="utf-8")
        shutil.copy2(self.parent, self.binary)
        handle = tempfile.TemporaryFile(dir=self.root)
        self.addCleanup(handle.close)
        self.descriptor = fcntl.fcntl(handle, fcntl.F_DUPFD, 128)
        self.addCleanup(os.close, self.descriptor)

    def scan(self, binary=None):
        def lower_limit():
            resource.setrlimit(resource.RLIMIT_NOFILE, (64, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))

        result = subprocess.run([binary or self.binary, self.repo], cwd=self.root,
                                preexec_fn=lower_limit,
                                env=self.env, pass_fds=(self.descriptor,), capture_output=True, timeout=8, check=True)
        return json.loads(result.stdout)

    def unavailable(self, binary=None):
        result = self.scan(binary)
        self.assertIsNotNone(result["unavailable_reason"])
        self.assertIsNone(result["repo_root"])

    def test_missing_replaced_and_restored(self):
        self.unavailable()
        shutil.copy2(self.worker, self.scanner)
        self.assertEqual(self.scan()["changed_files"], 1)
        marker = self.root / "unexpected"
        self.scanner.unlink()
        self.scanner.write_text(f'#!/bin/sh\n: > {shlex.quote(str(marker))}\n', encoding="utf-8")
        self.scanner.chmod(0o700)
        self.env["ORKWORKS_GIT_SCANNER_SHA256"] = hashlib.sha256(self.scanner.read_bytes()).hexdigest()
        self.unavailable()
        self.assertFalse(marker.exists())
        self.scanner.unlink()
        shutil.copy2(self.worker, self.scanner)
        self.assertTrue(self.scan()["dirty"])

    def test_layout_permissions_and_links(self):
        self.scanner.symlink_to(self.worker)
        self.unavailable()
        self.scanner.unlink()
        os.mkfifo(self.scanner)
        self.unavailable()
        self.scanner.unlink()
        shutil.copy2(self.worker, self.scanner)
        self.scanner.chmod(0o600)
        self.unavailable()
        self.scanner.chmod(0o700)
        os.link(self.scanner, self.root / "alias")
        self.unavailable()
        (self.root / "alias").unlink()
        self.unavailable(self.parent)

    def test_suspended_code_identity(self):
        # Only the temporary launcher and fixture copies participate.
        launcher = self.root / "check"
        subprocess.run(["/usr/bin/clang", "-Wall", "-Werror",
                        Path(__file__).with_name("git_scanner_identity.c"),
                        MANIFEST.parent / "src/git_scanner_identity.c",
                        "-framework", "Security", "-framework", "CoreFoundation",
                        "-o", launcher], check=True)
        for mode in ("original", "substitution", "restore"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory(dir=self.root) as work:
                path = Path(work) / "candidate"
                shutil.copy2(self.worker, path)
                self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), self.digest)
                if mode != "original":
                    path.rename(Path(work) / "saved")
                    shutil.copy2(self.sidecar, path)
                result = subprocess.run([launcher, self.cdhash, mode], cwd=work, env=self.env,
                                        capture_output=True, text=True, check=True, timeout=8)
                status = int(result.stdout)
                if mode == "original":
                    self.assertEqual(status, 0)
                else:
                    # Require an actual mismatch, not a setup or lookup failure.
                    self.assertIn(status, (-67050, -67034))
                if mode == "restore":
                    self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), self.digest)

        with tempfile.TemporaryDirectory(dir=self.root) as work:
            shutil.copy2(self.worker, Path(work) / "candidate")
            result = subprocess.run([launcher, self.cdhash, "stall"], cwd=work, env=self.env,
                                    capture_output=True, text=True, timeout=8)
            # The watchdog exits with 5 only after killing and reaping the child.
            self.assertEqual(result.returncode, 5)
            self.assertFalse(result.stdout)

    def build_probe(self):
        # A known probe replaces only the test driver's expected digest.
        # The actual sidecar stays pinned to the real scanner.
        subprocess.run(["/usr/bin/clang", "-Wall", "-Werror", f"-DPROBE_FD={self.descriptor}",
                        Path(__file__).with_name("git_scanner_probe.c"), "-o", self.scanner],
                       check=True)
        return hashlib.sha256(self.scanner.read_bytes()).hexdigest()

    def test_rejects_untrusted_identity_before_resume(self):
        digest = self.build_probe()
        self.env["ORKWORKS_GIT_SCANNER_CDHASH"] = code_hash(self.scanner)
        (self.repo / "record").touch()
        for pin in (None, "x" * 40, self.cdhash):
            with self.subTest(pin=pin):
                driver = compile_parent(digest, pin, include_sidecar=False)["git_scanner_parent"]
                self.binary.unlink()
                shutil.copy2(driver, self.binary)
                self.unavailable()
                self.assertFalse((self.repo / "ran").exists())

    def test_private_launch_and_timeout(self):
        digest = self.build_probe()
        probe = compile_parent(digest, code_hash(self.scanner), include_sidecar=False)["git_scanner_parent"]
        self.binary.unlink()
        shutil.copy2(probe, self.binary)
        self.env["SCANNER_PRIVATE"] = "synthetic"
        self.assertEqual(self.scan()["changed_files"], 7)
        (self.repo / "stall").touch()
        self.assertIn("timed out", self.scan()["unavailable_reason"])
        pid = int((self.repo / "pid").read_text())
        with self.assertRaises(ProcessLookupError):
            os.kill(pid, 0)
        (self.repo / "stall").unlink()
        (self.repo / "pipe").touch()
        self.unavailable()

    def test_invalid_build_pin_never_selects_a_helper(self):
        shutil.copy2(self.worker, self.scanner)
        driver = compile_parent("bad-pin", self.cdhash, include_sidecar=False)["git_scanner_parent"]
        self.binary.unlink()
        shutil.copy2(driver, self.binary)
        self.env["ORKWORKS_GIT_SCANNER_SHA256"] = self.digest
        self.unavailable()

    def test_selected_sidecar_declines_legacy_mode(self):
        result = subprocess.run([self.sidecar, MODE, self.repo], cwd=self.root,
                                env=self.env, capture_output=True, timeout=5)
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, b"")


if __name__ == "__main__":
    unittest.main()
