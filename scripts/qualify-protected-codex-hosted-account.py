"""Repeat the protected marker and permission checks with separate credentials."""

from contextlib import ExitStack
import grp
import hashlib
import os
from pathlib import Path
import platform
import pwd
import runpy
import secrets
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
SYSADMINCTL = "/usr/sbin/sysadminctl"
ACCOUNT = "orkworkscustodyfixture"
STAFF_GID = 20


def root(*args):
    subprocess.run([SUDO, "-n", *args], check=True, timeout=10)


def account():
    try:
        return pwd.getpwnam(ACCOUNT)
    except KeyError:
        return None


def check_account_unused():
    if account() is not None:
        raise RuntimeError("fixture account name is in use")


def sysadminctl(*args):
    try:
        return subprocess.run(
            [SUDO, "-n", SYSADMINCTL, *args],
            capture_output=True, text=True, timeout=20,
        )
    except (OSError, subprocess.TimeoutExpired):
        # Some invocations carry a disposable password in argv.
        raise RuntimeError("sysadminctl did not complete") from None


def check_sysadminctl():
    result = subprocess.run(
        [SYSADMINCTL, "-h"], capture_output=True, text=True, timeout=3,
    )
    help_text = result.stdout + result.stderr
    if not all(option in help_text for option in (
        "-addUser", "-deleteUser", "-fullName", "-home",
        "-shell", "-password", "-secureTokenStatus",
    )):
        raise RuntimeError("target macOS account commands are unavailable")


def provision_account(home):
    result = sysadminctl(
        "-addUser", ACCOUNT, "-fullName", "OrkWorks custody fixture",
        "-home", str(home), "-shell", "/usr/bin/false",
        "-password", "Fixture1!" + secrets.token_urlsafe(24),
    )
    record = account()
    if (
        result.returncode or record is None
        or record.pw_uid in {0, os.geteuid()} or record.pw_gid != STAFF_GID
        or record.pw_shell != "/usr/bin/false" or Path(record.pw_dir) != home
        or pwd.getpwuid(record.pw_uid).pw_name != ACCOUNT
    ):
        raise RuntimeError("temporary standard account provisioning unavailable")
    status = sysadminctl("-secureTokenStatus", ACCOUNT)
    if status.returncode or "Secure token is DISABLED" not in (status.stdout + status.stderr):
        raise RuntimeError("fixture account secure token absence was not confirmed")
    return record.pw_uid


def remove_account(home):
    if account() is not None:
        result = sysadminctl("-deleteUser", ACCOUNT)
        if result.returncode or account() is not None:
            raise RuntimeError("fixture account removal was not confirmed")
    if os.path.lexists(home):
        raise RuntimeError("fixture account home remains")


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


def check_worker(expected_uid):
    groups = set(os.getgroups()) | {os.getgid(), os.getegid()}
    forbidden_groups = {grp.getgrnam(name).gr_gid for name in ("admin", "wheel")}
    if (
        (os.getuid(), os.geteuid(), os.getgid(), os.getegid())
        != (expected_uid, expected_uid, STAFF_GID, STAFF_GID)
        or groups & forbidden_groups
    ):
        raise RuntimeError("worker has unexpected credentials")
    print(f"PASS separate worker credentials uid={os.geteuid()} gid={os.getegid()}", flush=True)
    record = account()
    if record is None or record.pw_uid != expected_uid:
        raise RuntimeError("worker account identity changed")
    return Path(record.pw_dir)


def worker_preflight(expected_uid):
    control = check_worker(expected_uid) / "permission-positive-control"
    with control.open("xb") as stream:
        stream.write(b"fixture")
    control.unlink()
    print("PASS worker can create and remove its own file", flush=True)

def worker(folder, digest, expected_uid):
    check_worker(expected_uid)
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


def run_worker(folder, worker_script, *args):
    subprocess.run(
        [SUDO, "-n", "-u", ACCOUNT, "--", "/usr/bin/env", "-i", "LC_ALL=C",
         "/usr/bin/python3", "-I", "-B", worker_script, *args],
        cwd=folder, check=True, timeout=20,
    )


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
        or os.geteuid() == 0
        or os.environ.get("GITHUB_ACTIONS") != "true"
        or os.path.lexists(ROOT)
        or os.path.lexists("/Library/OrkWorks-fixture-moved")
    ):
        raise RuntimeError("requires the approved ephemeral macOS arm64 runner")
    check_account_unused()
    check_sysadminctl()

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
            home = folder / "standard-account-home"
            cleanup.callback(remove_account, home)
            uid = provision_account(home)
            check_sudo_policy()
            run_worker(folder, worker_script, "--preflight", str(uid))

            root("/bin/mkdir", "-m", "0755", ROOT)
            cleanup.callback(root, "/bin/rmdir", ROOT)
            root("/bin/mkdir", "-m", "0755", STORE)
            cleanup.callback(root, "/bin/rmdir", STORE)
            version = install_marker(binary, digest)
            cleanup.callback(root, "/bin/rmdir", version)
            cleanup.callback(root, "/bin/rm", version / "codex")
            run_worker(folder, worker_script, "--worker", digest, str(uid))
    if os.path.lexists(ROOT):
        raise RuntimeError("fixture installation remains")
    check_account_unused()
    print("PASS fixture installation and temporary account removed", flush=True)


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1] == "--worker":
        worker(Path(__file__).resolve().parent, sys.argv[2], int(sys.argv[3]))
    elif len(sys.argv) == 3 and sys.argv[1] == "--preflight":
        worker_preflight(int(sys.argv[2]))
    elif len(sys.argv) == 1:
        provision()
    else:
        raise SystemExit("invalid fixture arguments")
