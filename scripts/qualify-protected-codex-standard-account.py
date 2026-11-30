"""One native ADR 0127 marker run on an approved host with an existing Standard account."""

import argparse
from contextlib import ExitStack
import grp
import hashlib
import os
from pathlib import Path
import platform
import pwd
import re
import runpy
import subprocess
import sys
import tempfile


PREVIOUS_FIXTURE = (
    "741f5dc9486a239721795352921d07b2947464ae"
    ":scripts/qualify-protected-codex-fixture.py"
)
ROOT = Path("/Library/OrkWorks")
STORE = ROOT / "Codex"
SUDO = "/usr/bin/sudo"
DSCL = "/usr/bin/dscl"
MOVED_ROOT = Path("/Library/OrkWorks-fixture-moved")


def root(*args):
    subprocess.run([SUDO, "-n", *args], stdin=subprocess.DEVNULL, check=True, timeout=10)


def preflight(host, account):
    if (
        platform.system() != "Darwin"
        or platform.machine() != "arm64"
        or platform.node() != host
        or os.getuid() != os.geteuid()
        or os.geteuid() == 0
    ):
        raise RuntimeError("requires the named disposable macOS arm64 host and a non-root provisioner")
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_.-]*", account):
        raise RuntimeError("invalid local account name")
    try:
        user = pwd.getpwnam(account)
    except KeyError:
        raise RuntimeError("worker account lookup failed") from None
    if user.pw_uid in {0, os.geteuid()}:
        raise RuntimeError("requires a worker distinct from the provisioner and root")
    local = subprocess.run(
        [DSCL, ".", "-read", f"/Users/{account}", "UniqueID"],
        capture_output=True, text=True, timeout=5,
    )
    if local.returncode != 0 or local.stdout.split() != ["UniqueID:", str(user.pw_uid)]:
        raise RuntimeError("local worker account was not confirmed")
    policy = subprocess.run(
        [SUDO, "-n", "--", "/usr/bin/env", "-i", "LC_ALL=C", SUDO, "-n", "-l", "-U", account],
        capture_output=True, text=True, timeout=5,
    )
    denial = f"User {account} is not allowed to run sudo on {host.split('.')[0]}."
    lines = [line for stream in (policy.stdout, policy.stderr) for line in stream.splitlines() if line]
    if policy.returncode != 1 or lines != [denial]:
        raise RuntimeError("worker account sudo denial was not confirmed")
    print("PASS local worker account explicitly denied sudo", flush=True)
    return user.pw_uid, user.pw_gid


def worker(folder, uid, gid, digest):
    groups = set(os.getgroups()) | {os.getgid(), os.getegid()}
    forbidden_groups = {grp.getgrnam(name).gr_gid for name in ("admin", "wheel")}
    if (
        (os.getuid(), os.geteuid(), os.getgid(), os.getegid()) != (uid, uid, gid, gid)
        or uid == 0
        or groups & forbidden_groups
    ):
        raise RuntimeError("worker has unexpected credentials")
    print(f"PASS worker real/effective uid={uid} gid={gid} without admin or wheel", flush=True)
    with tempfile.TemporaryDirectory(prefix="orkworks-custody-control-", dir="/private/tmp") as temp:
        control = Path(temp) / "control"
        control.write_bytes(b"fixture scratch")
        control.unlink()
    print("PASS worker scratch creation and removal", flush=True)
    if digest is None:
        return

    fixture = runpy.run_path(str(folder / "previous_fixture.py"))
    marker = fixture["checked_marker"](digest, folder / "inspect-fd")
    if marker != "marker-A":
        raise AssertionError("wrong protected marker")
    print("PASS exact protected marker A", flush=True)

    deny = fixture["must_deny_syscall"]
    version = STORE / digest
    target = version / "codex"
    deny("open executable for writing", lambda: os.close(os.open(target, os.O_WRONLY)))
    deny("chmod executable", lambda: os.chmod(target, 0o755))
    acl = subprocess.run(
        ["/bin/chmod", "+a", "everyone allow write", target],
        capture_output=True, text=True, timeout=3,
    )
    if acl.returncode == 0 or "not permitted" not in acl.stderr.lower():
        raise AssertionError("ACL edit denial was not confirmed")
    print("PASS unprivileged ACL edit denied", flush=True)
    deny("rename executable", lambda: os.rename(target, version / "moved"))
    deny("delete executable", lambda: os.unlink(target))
    deny("replace version parent", lambda: os.rename(version, STORE / "moved"))
    deny("replace managed root", lambda: os.rename(ROOT, MOVED_ROOT))


def install_marker(binary, digest):
    stage = STORE / ".stage-standard-account"
    version = STORE / digest
    root("/bin/mkdir", "-m", "0700", stage)
    try:
        root("/usr/bin/install", "-o", "root", "-g", "wheel", "-m", "0555", binary, stage / "codex")
        root("/bin/chmod", "0755", stage)
        root("/bin/mv", "-n", stage, version)
        if stage.exists():
            raise RuntimeError("fixture version was not published")
    finally:
        if stage.exists():
            if os.path.lexists(stage / "codex"):
                root("/bin/rm", stage / "codex")
            root("/bin/rmdir", stage)
    return version


def run_as_worker(folder, account, uid, gid, digest=None):
    command = [
        SUDO, "-n", "-u", account, "--", "/usr/bin/env", "-i", "LC_ALL=C",
        "/usr/bin/python3", "-I", "-B", str(folder / "standard_account.py"),
        "--worker", str(uid), str(gid),
    ]
    if digest is not None:
        command.append(digest)
    subprocess.run(command, cwd=folder, stdin=subprocess.DEVNULL, check=True, timeout=20)


def provision(host, account):
    uid, gid = preflight(host, account)
    if os.path.lexists(ROOT) or os.path.lexists(MOVED_ROOT):
        raise RuntimeError("requires a disposable host without an existing installation or fixture residue")

    for command in (
        ["/usr/bin/sw_vers"],
        ["/usr/bin/xcrun", "--sdk", "macosx", "--show-sdk-version"],
    ):
        subprocess.run(command, stdin=subprocess.DEVNULL, check=True, timeout=10)
    script_path = Path(__file__).resolve()
    script = script_path.read_bytes()
    print(f"fixture_sha256={hashlib.sha256(script).hexdigest()} arch={platform.machine()}", flush=True)
    print(f"reference_fixture={PREVIOUS_FIXTURE}", flush=True)

    with tempfile.TemporaryDirectory(prefix="orkworks-2353-", dir="/private/tmp") as temp:
        folder = Path(temp)
        (folder / "standard_account.py").write_bytes(script)
        folder.chmod(0o755)
        run_as_worker(folder, account, uid, gid)

        previous = folder / "previous_fixture.py"
        previous.write_bytes(subprocess.check_output(
            ["/usr/bin/git", "--no-replace-objects", "show", PREVIOUS_FIXTURE],
            cwd=script_path.parent.parent, stdin=subprocess.DEVNULL, timeout=10,
        ))
        fixture = runpy.run_path(str(previous))
        fixture["compile_c"](folder, "inspect-fd", fixture["FD_CHECK"])
        binary = fixture["compile_c"](
            folder, "marker-A",
            '#include <stdio.h>\nint main(void) { puts("marker-A"); return 0; }\n',
        )
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()

        with ExitStack() as cleanup:
            root("/bin/mkdir", "-m", "0755", ROOT)
            cleanup.callback(root, "/bin/rmdir", ROOT)
            root("/bin/mkdir", "-m", "0755", STORE)
            cleanup.callback(root, "/bin/rmdir", STORE)
            version = install_marker(binary, digest)
            cleanup.callback(root, "/bin/rmdir", version)
            cleanup.callback(root, "/bin/rm", version / "codex")
            try:
                run_as_worker(folder, account, uid, gid, digest)
            except (subprocess.TimeoutExpired, KeyboardInterrupt):
                cleanup.pop_all()
                raise RuntimeError(
                    "worker interrupted or timed out; installation retained pending confirmed quiescence"
                ) from None

    if os.path.lexists(ROOT) or os.path.lexists(MOVED_ROOT):
        raise RuntimeError("fixture installation remains")
    print("PASS protected installation and scratch files removed", flush=True)


if __name__ == "__main__":
    if len(sys.argv) in {4, 5} and sys.argv[1] == "--worker":
        worker(
            Path(__file__).resolve().parent, int(sys.argv[2]), int(sys.argv[3]),
            sys.argv[4] if len(sys.argv) == 5 else None,
        )
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--host", required=True, help="approved host, as reported by hostname")
        parser.add_argument("--account", required=True, help="existing local Standard account")
        arguments = parser.parse_args()
        provision(arguments.host, arguments.account)
