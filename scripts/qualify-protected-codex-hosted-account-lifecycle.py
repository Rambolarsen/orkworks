"""One hosted account-lifecycle qualification for ADR 0127."""

import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import platform
import pwd
import re
import runpy
import shutil
import subprocess
import sys
import tempfile
import time


ACCOUNT = "orkworkscustodyfixture"
SUDO = "/usr/bin/sudo"
STAFF_GID = 20
REMOVAL_OBSERVATION_SECONDS = (0, 5, 15, 30, 60, 120)
ARCHIVED_FIXTURE = (
    "708ebedd36785e1adca38f57c17e3e3b29af9baa"
    ":scripts/qualify-protected-codex-hosted-account.py"
)
SCRATCH_WORKER = (
    "805dd03957e36dd6f8cec6d421750e9a8a021b86"
    ":scripts/qualify-protected-codex-standard-account.py"
)
FIXTURE_PATH = "scripts/qualify-protected-codex-hosted-account-lifecycle.py"


def classify_policy(result, host):
    if result.returncode != 0 or result.stderr:
        return "unexpected"
    if result.stdout == f"User {ACCOUNT} is not allowed to run sudo on {host}.\n":
        return "denied"
    if f"User {ACCOUNT} may run the following commands on {host}:" in result.stdout.splitlines():
        return "privileges-present"
    return "unexpected"


def check_policy():
    try:
        result = subprocess.run(
            [SUDO, "-n", "-u", "root", "--", "/usr/bin/env", "-i", "LC_ALL=C",
             SUDO, "-n", "-l", "-U", ACCOUNT],
            stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        raise RuntimeError("sudo policy query did not complete") from None
    verdict = classify_policy(result, platform.node().split(".")[0])
    print(f"sudo_exit={result.returncode} sudo_policy={verdict}", flush=True)
    if verdict != "denied":
        raise RuntimeError("worker account sudo denial was not confirmed")


def local_account_present():
    try:
        result = subprocess.run(
            ["/usr/bin/dscl", ".", "-list", "/Users"],
            stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=5,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None
    names = result.stdout.splitlines()
    if result.returncode != 0 or result.stderr or "root" not in names:
        return None
    return ACCOUNT in names


def account_identity(record):
    return (record.pw_name, record.pw_uid, record.pw_gid, str(Path(record.pw_dir)), record.pw_shell)


def classify_lookup(lookup, selector, expected):
    try:
        record = lookup(selector)
    except KeyError:
        return "absent"
    except OSError:
        return "unavailable"
    return "fixture" if account_identity(record) == expected else "other"


def posix_lookup(expected):
    return (
        classify_lookup(pwd.getpwnam, expected[0], expected),
        classify_lookup(pwd.getpwuid, expected[1], expected),
    )


def fresh_posix(expected):
    unavailable = ("unavailable", "unavailable")
    try:
        result = subprocess.run(
            ["/usr/bin/python3", "-I", "-B", str(Path(__file__).resolve()), "--observe-posix"],
            input=json.dumps(expected), capture_output=True, text=True, timeout=10,
        )
    except (OSError, UnicodeError, subprocess.TimeoutExpired):
        return unavailable
    labels = result.stdout.split()
    accepted = {"absent", "fixture", "other", "unavailable"}
    if result.returncode or result.stderr or len(labels) != 2 or not set(labels) <= accepted:
        return unavailable
    return labels[0], labels[1]


def remove_account(archived, home, uid):
    record = archived["account"]()
    expected = (ACCOUNT, uid, STAFF_GID, str(home), "/usr/bin/false")
    if record is None or account_identity(record) != expected:
        raise RuntimeError("fixture account identity changed")
    result = archived["sysadminctl"]("-deleteUser", ACCOUNT)
    started = time.monotonic()
    print(f"delete_exit={result.returncode}", flush=True)
    for offset in REMOVAL_OBSERVATION_SECONDS:
        wait = started + offset - time.monotonic()
        if wait > 0:
            time.sleep(wait)
        directory = local_account_present()
        parent_name, parent_uid = posix_lookup(expected)
        fresh_name, fresh_uid = fresh_posix(expected)
        home_present = os.path.lexists(home)
        print(
            f"removal_elapsed_s={time.monotonic() - started:.1f} "
            f"local_record_present={directory} home_present={home_present} "
            f"parent_name={parent_name} parent_uid={parent_uid} "
            f"fresh_name={fresh_name} fresh_uid={fresh_uid}",
            flush=True,
        )
        # Observe only the fixture record's continued visibility after deletion.
        if result.returncode or directory is not False or home_present:
            break
        states = {parent_name, parent_uid, fresh_name, fresh_uid}
        if states == {"absent"}:
            return
        if not states <= {"absent", "fixture"}:
            break
    raise RuntimeError("fixture account removal was not confirmed")


def read_git_object(repo, spec):
    return subprocess.check_output(
        ["/usr/bin/git", "--no-replace-objects", "show", spec],
        cwd=repo, stdin=subprocess.DEVNULL, timeout=10,
    )


def run_worker(script, uid):
    # The pinned worker's mode without a digest only checks identity and scratch.
    try:
        result = subprocess.run(
            [SUDO, "-n", "-u", ACCOUNT, "--", "/usr/bin/env", "-i", "LC_ALL=C",
             "/usr/bin/python3", "-I", "-B", str(script), "--worker",
             str(uid), str(STAFF_GID)],
            cwd=script.parent, stdin=subprocess.DEVNULL, capture_output=True, timeout=45,
        )
    except subprocess.TimeoutExpired:
        raise RuntimeError("worker timed out before confirmed completion") from None
    except OSError:
        raise RuntimeError("worker launch was unavailable") from None
    expected = [
        f"PASS worker real/effective uid={uid} gid={STAFF_GID} without admin or wheel".encode("ascii"),
        b"PASS worker scratch creation and removal",
    ]
    if result.returncode or result.stdout.splitlines() != expected or result.stderr:
        print(f"worker_exit={result.returncode} worker_proof=unconfirmed", flush=True)
        raise RuntimeError("worker completion and scratch proof were not confirmed")
    print(f"worker_exit=0 worker_uid={uid} worker_gid={STAFF_GID} worker_scratch=passed", flush=True)


def qualify(commit):
    if (
        platform.system() != "Darwin"
        or platform.machine() != "arm64"
        or not platform.mac_ver()[0].startswith("15.")
        or os.getuid() != os.geteuid()
        or os.geteuid() == 0
        or os.environ.get("GITHUB_ACTIONS") != "true"
        or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
        or os.environ.get("GITHUB_REPOSITORY") != "Rambolarsen/orkworks"
        or os.environ.get("GITHUB_RUN_ATTEMPT") != "1"
    ):
        raise RuntimeError("requires the approved first-attempt hosted macOS 15 arm64 runner")
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise RuntimeError("requires the full approved fixture commit")
    script_path = Path(__file__).resolve()
    repo = script_path.parent.parent
    script = script_path.read_bytes()
    if script != read_git_object(repo, f"{commit}:{FIXTURE_PATH}"):
        raise RuntimeError("running fixture does not match the approved commit")
    print(f"fixture_commit={commit} fixture_sha256={hashlib.sha256(script).hexdigest()}", flush=True)
    for command in (["/usr/bin/sw_vers"], ["/usr/bin/xcrun", "--sdk", "macosx", "--show-sdk-version"]):
        subprocess.run(command, stdin=subprocess.DEVNULL, check=True, timeout=10)

    with ExitStack() as scratch:
        folder = Path(tempfile.mkdtemp(prefix="orkworks-2353-account-", dir="/private/tmp"))
        scratch.callback(shutil.rmtree, folder)
        provisioner_script = folder / "account_provisioner.py"
        provisioner_script.write_bytes(read_git_object(repo, ARCHIVED_FIXTURE))
        worker_script = folder / "standard_account.py"
        worker_script.write_bytes(read_git_object(repo, SCRATCH_WORKER))
        worker_script.chmod(0o644)
        folder.chmod(0o755)
        archived = runpy.run_path(str(provisioner_script))
        if local_account_present() is not False or archived["account"]() is not None:
            raise RuntimeError("fixture account absence was not confirmed before provisioning")
        archived["check_sysadminctl"]()
        home = folder / "standard-account-home"

        def keep_scratch():
            scratch.pop_all()
            print("account cleanup unconfirmed; retained fixture scratch", flush=True)

        try:
            uid = archived["provision_account"](home)
        except (Exception, KeyboardInterrupt):
            keep_scratch()
            raise
        try:
            check_policy()
        except (Exception, KeyboardInterrupt):
            # The worker has not started, so the owned account can be removed.
            try:
                remove_account(archived, home, uid)
            except (Exception, KeyboardInterrupt):
                keep_scratch()
                raise
            raise
        try:
            run_worker(worker_script, uid)
            remove_account(archived, home, uid)
        except (Exception, KeyboardInterrupt):
            keep_scratch()
            raise

    print("PASS Standard account preflight and confirmed removal", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--commit", help="full approved fixture commit")
    mode.add_argument("--observe-posix", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.observe_posix:
        print(" ".join(posix_lookup(tuple(json.load(sys.stdin)))))
    else:
        qualify(args.commit)
