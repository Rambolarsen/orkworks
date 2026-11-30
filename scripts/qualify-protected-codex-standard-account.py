"""Repeat the protected marker and permission checks with separate credentials."""

from contextlib import ExitStack
import grp
import hashlib
import os
from pathlib import Path
import platform
import pwd
import runpy
import subprocess
import sys
import tempfile
import uuid


PREVIOUS_FIXTURE = (
    "741f5dc9486a239721795352921d07b2947464ae"
    ":scripts/qualify-protected-codex-fixture.py"
)
ROOT = Path("/Library/OrkWorks")
STORE = ROOT / "Codex"
SUDO = "/usr/bin/sudo"
DSCL = "/usr/bin/dscl"
ACCOUNT = "orkworkscustodyfixture"
ACCOUNT_RECORD = f"/Users/{ACCOUNT}"
ACCOUNT_UID = 61300
STAFF_GID = 20


def root(*args):
    subprocess.run([SUDO, "-n", *args], check=True, timeout=10)


def check_account_unused():
    for lookup, key in ((pwd.getpwnam, ACCOUNT), (pwd.getpwuid, ACCOUNT_UID)):
        try:
            lookup(key)
        except KeyError:
            continue
        raise RuntimeError("fixture account name or UID is in use")


def check_sudo_policy():
    policy = subprocess.run(
        [SUDO, "-n", SUDO, "-n", "-l", "-U", ACCOUNT],
        capture_output=True, text=True, timeout=5,
    )
    if policy.returncode != 1 or "not allowed to run sudo" not in (
        policy.stdout + policy.stderr
    ):
        raise RuntimeError("fixture account sudo denial was not confirmed")
    print("PASS account has no sudo authorization", flush=True)


def worker(folder, digest):
    groups = set(os.getgroups()) | {os.getgid(), os.getegid()}
    forbidden_groups = {grp.getgrnam(name).gr_gid for name in ("admin", "wheel")}
    if (
        (os.getuid(), os.geteuid(), os.getgid(), os.getegid())
        != (ACCOUNT_UID, ACCOUNT_UID, STAFF_GID, STAFF_GID)
        or groups & forbidden_groups
    ):
        raise RuntimeError("worker has unexpected credentials")
    print(f"PASS separate worker credentials uid={os.geteuid()} gid={os.getegid()}", flush=True)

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
    deny("replace managed root", lambda: os.rename(ROOT, Path("/Library/OrkWorks-fixture-moved")))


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


def provision():
    if (
        platform.system() != "Darwin" or platform.machine() != "arm64"
        or os.geteuid() in {0, ACCOUNT_UID}
        or os.environ.get("GITHUB_ACTIONS") != "true"
        or os.path.lexists(ROOT)
        or os.path.lexists("/Library/OrkWorks-fixture-moved")
    ):
        raise RuntimeError("requires the approved ephemeral macOS arm64 runner")
    check_account_unused()

    with tempfile.TemporaryDirectory(prefix="orkworks-2353-", dir="/private/tmp") as temp:
        folder = Path(temp)
        previous = folder / "previous_fixture.py"
        previous.write_bytes(subprocess.check_output(["git", "show", PREVIOUS_FIXTURE], timeout=10))
        fixture = runpy.run_path(str(previous))
        fixture["compile_c"](folder, "inspect-fd", fixture["FD_CHECK"])
        binary = fixture["compile_c"](
            folder, "marker-A",
            '#include <stdio.h>\nint main(void) { puts("marker-A"); return 0; }\n',
        )
        digest = hashlib.sha256(binary.read_bytes()).hexdigest()
        worker_script = folder / "standard_account.py"
        worker_script.write_bytes(Path(__file__).read_bytes())
        folder.chmod(0o755)

        with ExitStack() as cleanup:
            root(DSCL, ".", "-create", ACCOUNT_RECORD)
            cleanup.callback(root, DSCL, ".", "-delete", ACCOUNT_RECORD)
            attributes = {
                "UniqueID": str(ACCOUNT_UID), "PrimaryGroupID": str(STAFF_GID),
                "UserShell": "/usr/bin/false", "RealName": "OrkWorks custody fixture",
                "NFSHomeDirectory": "/var/empty", "GeneratedUID": str(uuid.uuid4()).upper(),
                "Password": "*",
            }
            for key, value in attributes.items():
                root(DSCL, ".", "-create", ACCOUNT_RECORD, key, value)
            check_sudo_policy()

            root("/bin/mkdir", "-m", "0755", ROOT)
            cleanup.callback(root, "/bin/rmdir", ROOT)
            root("/bin/mkdir", "-m", "0755", STORE)
            cleanup.callback(root, "/bin/rmdir", STORE)
            version = install_marker(binary, digest)
            cleanup.callback(root, "/bin/rmdir", version)
            cleanup.callback(root, "/bin/rm", version / "codex")
            subprocess.run(
                [SUDO, "-n", "-u", ACCOUNT, "--", "/usr/bin/env", "-i", "LC_ALL=C",
                 "/usr/bin/python3", "-I", "-B", worker_script, "--worker", digest],
                cwd=folder, check=True, timeout=20,
            )
    if os.path.lexists(ROOT):
        raise RuntimeError("fixture installation remains")
    check_account_unused()
    print("PASS fixture installation and temporary account removed", flush=True)


if __name__ == "__main__":
    if len(sys.argv) == 3 and sys.argv[1] == "--worker":
        worker(Path(__file__).resolve().parent, sys.argv[2])
    elif len(sys.argv) == 1:
        provision()
    else:
        raise SystemExit("invalid fixture arguments")
