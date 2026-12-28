"""ADR 0145 disposable runner probe. Never pass a key through argv or logs."""
import hmac
import os
import shutil
from pathlib import Path
import secrets
import subprocess
import sys
from tempfile import TemporaryDirectory

MISSING, DIFFERENT, NO_ENTITLEMENT, ROTATED = 41, 42, 43, 44
HERE = Path(__file__).resolve().parent


def hosted():
    return (os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("ORKWORKS_PROBE_RUNNER") == "github-hosted")


def expect(actual, expected, operation):
    if actual != expected:
        raise RuntimeError(f"{operation} returned unexpected status {actual}")


def exercise(call, allow_missing_entitlement=False):
    with TemporaryDirectory() as directory:
        return exercise_files(call, allow_missing_entitlement, Path(directory))


def exercise_files(call, allow_missing_entitlement, root):
    first, second, key_name, spare = (secrets.token_hex(16) for _ in range(4))
    control, key = secrets.token_bytes(32), secrets.token_bytes(32)
    candidate = root / "candidate"
    backup = root / "backup"
    candidate.write_bytes(secrets.token_bytes(64))
    shutil.copyfile(candidate, backup)

    def checkpoint():
        return hmac.digest(key, candidate.read_bytes(), "sha256")

    def review(entry=first):
        # The controller retains an oracle for the synthetic key. Never use
        # that copy as a fallback when the native entry is unavailable.
        status = call("read", key_name, key)
        if status == MISSING:
            return "key-loss-held"
        expect(status, 0, "verify fixture key")
        status = call("read", entry, checkpoint())
        if status == MISSING:
            return "checkpoint-loss-held"
        if status == DIFFERENT:
            return "stale-rejected"
        expect(status, 0, "verify fixture checkpoint")
        return "match"

    old = checkpoint()
    candidate.write_bytes(secrets.token_bytes(64))
    new = checkpoint()
    owned = []
    try:
        for name, value in ((first, old), (second, control), (key_name, key), (spare, old)):
            status = call("read", name, value)
            if allow_missing_entitlement and not owned and status == NO_ENTITLEMENT:
                return "missing-entitlement"
            expect(status, MISSING, "initial absence")
            try:
                status = call("create", name, value)
                if allow_missing_entitlement and not owned and status == NO_ENTITLEMENT:
                    return "missing-entitlement"
                expect(status, 0, "create")
            except (RuntimeError, subprocess.SubprocessError, OSError):
                # The write may have committed before the helper stopped.
                if call("read", name, value) == 0:
                    owned.append((name, value))
                raise
            owned.append((name, value))
            expect(call("read", name, value), 0, "fresh process read")
        expect(call("rotate", first, new), 0, "abrupt writer exit")
        expect(review(), "match", "current file")
        shutil.copyfile(backup, candidate)
        for _ in range(2):
            expect(call("read", first, new), 0, "recover latest")
            expect(review(), "stale-rejected", "restored older file")
            expect(call("read", second, control), 0, "independent checkpoint")

        # Negative control: authorized rollback of the checkpoint as well.
        expect(call("rotate", first, old), 0, "restore previous checkpoint")
        expect(review(), "match", "paired rollback")
        expect(call("read", first, new), DIFFERENT, "rolled back checkpoint")

        # Lose a separate, matching checkpoint without recreating it or
        # disturbing the original checkpoint used for the key-loss case.
        expect(review(spare), "match", "verify spare checkpoint")
        expect(call("delete", spare, old), 0, "simulate checkpoint loss")
        for _ in range(2):
            expect(review(spare), "checkpoint-loss-held", "missing fixture checkpoint")
            expect(call("read", first, old), 0, "original checkpoint remains")
            expect(call("read", second, control), 0, "unrelated fixture survives")
        owned.remove((spare, old))

        # Keep matching files and checkpoint, remove only the fixture key.
        expect(call("delete", key_name, key), 0, "simulate key loss")
        for _ in range(2):
            expect(call("read", first, old), 0, "matching checkpoint remains")
            expect(review(), "key-loss-held", "missing fixture key")
            expect(call("read", second, control), 0, "unrelated fixture survives")
        owned.remove((key_name, key))  # Both readers confirmed absence.
        return "stale-rejected, checkpoint-loss-held, key-loss-held, rollback-undetectable"
    finally:
        failed = False
        for name, value in reversed(owned):
            try:
                if name in (key_name, spare):
                    # A lost delete response can leave the fixture absent.
                    status = call("read", name, value)
                    if status == MISSING:
                        continue
                    expect(status, 0, "verify fixture ownership")
                expect(call("delete", name, value), 0, "remove fixture")
                expect(call("read", name, value), MISSING, "verify removal")
            except (RuntimeError, subprocess.SubprocessError, OSError):
                failed = True
        if failed:
            raise RuntimeError("disposable credential cleanup failed")


def probe(binary, backend):
    password = secrets.token_bytes(32) if backend == "file-control" else b""

    def call(action, name, value):
        result = subprocess.run([str(binary), backend, action, name], input=value + password,
                                stdout=subprocess.DEVNULL, timeout=20)
        if action == "rotate":
            expect(result.returncode, ROTATED, "native writer termination")
            return 0
        return result.returncode

    if password:
        expect(call("init", "0" * 32, bytes(32)), 0, "create isolated keychain")
    try:
        outcome = exercise(call, allow_missing_entitlement=backend == "data-protection")
    finally:
        if password:
            expect(call("drop", "0" * 32, bytes(32)), 0, "delete isolated keychain")
    message = f"{backend} - {outcome}"
    print(message)
    if outcome == "missing-entitlement":
        print("::warning::Data Protection Keychain unavailable to this build. Qualification blocked.")
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as report:
        report.write(f"- {message}\n")


def main():
    if not hosted():
        raise SystemExit("Disposable GitHub-hosted runners only")
    with TemporaryDirectory(dir=os.environ["RUNNER_TEMP"]) as directory:
        binary = Path(directory) / "checkpoint"
        if sys.platform == "darwin":
            subprocess.run(["/usr/bin/clang", "-fobjc-arc", "-framework", "Foundation",
                            "-framework", "Security", "-Wno-deprecated-declarations",
                            str(HERE / "erasure_native.m"), "-o", str(binary)], check=True)
            probe(binary, "data-protection")
            probe(binary, "file-control")
        elif sys.platform == "win32":
            binary = binary.with_suffix(".exe")
            compiler = Path(os.environ["WINDIR"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"
            subprocess.run([str(compiler), "/nologo", "/r:System.Security.dll",
                            "/out:" + str(binary), str(HERE / "erasure_native.cs")], check=True)
            probe(binary, "windows")
        else:
            raise SystemExit("Unsupported platform")


if __name__ == "__main__":
    main()
