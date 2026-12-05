"""One hosted Standard account and protected-marker qualification for ADR 0132."""

import argparse
from contextlib import ExitStack, contextmanager
import hashlib
import json
import os
from pathlib import Path
import platform
import pwd
import re
import runpy
import shutil
import stat
import subprocess
import sys
import tempfile


ACCOUNT = "orkworkscustodyfixture"
SUDO = "/usr/bin/sudo"
STAFF_GID = 20
CLEAR_REMOVAL = "local_record_present=False home_present=False fresh_name=absent fresh_uid=absent"
ARCHIVED_FIXTURE = (
    "708ebedd36785e1adca38f57c17e3e3b29af9baa"
    ":scripts/qualify-protected-codex-hosted-account.py"
)
SCRATCH_WORKER = (
    "805dd03957e36dd6f8cec6d421750e9a8a021b86"
    ":scripts/qualify-protected-codex-standard-account.py"
)
FIXTURE_PATH = "scripts/qualify-protected-codex-hosted-account-lifecycle.py"
STOCK_PATH = "scripts/qualify-protected-codex-hosted-stock.py"
STOCK_DIGEST = "112fae7a5a1223e673c8a1791d32338f37df8b527ff1159bb8adac6c4dbf1b4b"
STOCK_BYTES = 241_555_024
STARTUP_SCRIPTS = (
    "qualify-protected-codex-hosted-startup.py",
    "qualify-codex-startup-screen.py",
    "qualify-codex-startup-wire.py",
)
STARTUP_RECEIPT_SUFFIX = " startup=paired_clean zero_default_accepts=confirmed"
STOCK_ARCHIVE_DIGEST = "07c3c7ca376a8f791115342f53138dda37e97cfa29b8125d0652d93784894b5d"
MARKER_WORKER_PASS = "marker_worker_exit=0 marker_launch=passed mutation_denials=7"
LIBRARY_MOUNT = r"(?:/|/System/Volumes/Data)"
MARKER_WORKER_RECEIPT = rf"{MARKER_WORKER_PASS} library_mount={LIBRARY_MOUNT} marker_sha256=[0-9a-f]{{64}}"
STOCK_WORKER_RECEIPT = (
    r"stock_worker_exit=0 stock_version=0\.160\.0 isolation=Advertised"
    rf" library_mount={LIBRARY_MOUNT} hash_ms=[0-9]{{1,6}}"
    rf" archive_sha256={STOCK_ARCHIVE_DIGEST} executable_sha256={STOCK_DIGEST}"
    r" private_home=outside_system_temp identity_rechecks=passed"
)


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


def local_record_matches(expected):
    fields = ("RecordName", "UniqueID", "PrimaryGroupID", "NFSHomeDirectory", "UserShell")
    try:
        result = subprocess.run(
            ["/usr/bin/dscl", ".", "-read", f"/Users/{ACCOUNT}", *fields],
            stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=5,
        )
    except (OSError, UnicodeError, subprocess.TimeoutExpired):
        return False
    if result.returncode or result.stderr:
        return False
    return sorted(result.stdout.splitlines()) == sorted(
        f"{field}: {value}" for field, value in zip(fields, expected)
    )


def delete_account(archived, home, uid):
    record = archived["account"]()
    expected = (ACCOUNT, uid, STAFF_GID, str(home), "/usr/bin/false")
    if record is None or account_identity(record) != expected:
        raise RuntimeError("fixture account identity changed")
    fresh = run_phase(Path(__file__).resolve(), "--observe-target", expected, 10)
    if fresh.returncode or fresh.stderr or fresh.stdout.split() != ["fixture", "fixture"]:
        raise RuntimeError("fresh process did not confirm the fixture identity")
    if not local_record_matches(expected):
        raise RuntimeError("fixture account identity changed in the local directory")
    print("predelete_identity=confirmed", flush=True)
    result = archived["sysadminctl"]("-deleteUser", ACCOUNT)
    print(f"delete_exit={result.returncode}", flush=True)
    if result.returncode:
        raise RuntimeError("fixture account deletion failed")


def verify_removal(home, uid):
    directory = local_account_present()
    try:
        home.lstat()
    except FileNotFoundError:
        home_present = False
    except OSError:
        home_present = None
    else:
        home_present = True
    name, by_uid = posix_lookup((ACCOUNT, uid, STAFF_GID, str(home), "/usr/bin/false"))
    print(
        f"local_record_present={directory} home_present={home_present} "
        f"fresh_name={name} fresh_uid={by_uid}",
        flush=True,
    )
    return directory is False and home_present is False and name == by_uid == "absent"


def read_git_object(repo, spec):
    return subprocess.check_output(
        ["/usr/bin/git", "--no-replace-objects", "show", spec],
        cwd=repo, stdin=subprocess.DEVNULL, timeout=10,
    )


def invoke_worker(script, uid, arguments, timeout):
    command = [
        SUDO, "-n", "-u", ACCOUNT, "--", "/usr/bin/env", "-i", "LC_ALL=C",
        "/usr/bin/python3", "-I", "-B", str(script), "--worker", str(uid), str(STAFF_GID),
    ]
    try:
        return subprocess.run(
            [*command, *arguments],
            cwd=script.parent, stdin=subprocess.DEVNULL, capture_output=True, timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        raise RuntimeError("worker timed out before confirmed completion") from None
    except OSError:
        raise RuntimeError("worker launch was unavailable") from None


def scratch_receipt(uid):
    return [
        f"PASS worker real/effective uid={uid} gid={STAFF_GID} without admin or wheel".encode("ascii"),
        b"PASS worker scratch creation and removal",
    ]


def verify_worker_receipt(result, patterns, phase):
    lines = result.stdout.splitlines()
    if (
        result.returncode or result.stderr or len(lines) != len(patterns)
        or any(re.fullmatch(pattern, line) is None for pattern, line in zip(patterns, lines))
    ):
        print(f"{phase}_exit={result.returncode} {phase}_proof=unconfirmed", flush=True)
        raise RuntimeError("worker exit or proof was not confirmed")
    return lines


def run_worker(script, uid, digest=None):
    arguments = () if digest is None else (digest,)
    result = invoke_worker(script, uid, arguments, 45)
    expected = scratch_receipt(uid)
    mount_index = len(expected)
    if digest is not None:
        denied = rb"errno=(?:1|13|30)"
        expected.extend((
            b"Library boot-volume view: " + LIBRARY_MOUNT.encode("ascii"),
            rb"PASS exact protected marker A",
            rb"PASS unprivileged open executable for writing: " + denied,
            rb"PASS unprivileged chmod executable: " + denied,
            rb"PASS unprivileged ACL edit denied",
            rb"PASS unprivileged rename executable: " + denied,
            rb"PASS unprivileged delete executable: " + denied,
            rb"PASS unprivileged replace version parent: " + denied,
            rb"PASS unprivileged replace managed root: " + denied,
        ))
    phase = "marker_worker" if digest is not None else "worker"
    lines = verify_worker_receipt(result, expected, phase)
    if digest is not None:
        mount = lines[mount_index].decode("ascii").removeprefix("Library boot-volume view: ")
        print(f"{MARKER_WORKER_PASS} library_mount={mount} marker_sha256={digest}", flush=True)
    else:
        print(f"worker_exit=0 worker_uid={uid} worker_gid={STAFF_GID} worker_scratch=passed", flush=True)


def run_stock_worker(script, uid, area, startup=False):
    arguments = (str(area), "--startup") if startup else (str(area),)
    result = invoke_worker(script, uid, arguments, 240 if startup else 120)
    expected = scratch_receipt(uid) + [
        rb"PASS private fixture home outside system temporary root",
        b"boot data mount=" + LIBRARY_MOUNT.encode("ascii"),
        f"verified protected executable sha256={STOCK_DIGEST} bytes={STOCK_BYTES} ".encode("ascii")
        + rb"hash_ms=[0-9]{1,6}",
        rb"PASS strict OpenAI Developer ID requirement",
        rb"PASS exact standalone binary notarization",
        rb"PASS 15 platform library references",
        rb"PASS parsed version=0\.160\.0",
        rb"PASS isolation advertisement=Advertised",
        rb"PASS protected identity rechecked around both probes",
        rb"PASS stock probe scratch removed",
    ]
    if startup:
        expected.insert(-2, rb"PASS paired native startup isolation and socket cleanup")
    try:
        lines = verify_worker_receipt(result, expected, "stock_worker")
    except RuntimeError:
        verified = 0
        for pattern, line in zip(expected, result.stdout.splitlines()):
            if re.fullmatch(pattern, line) is None:
                break
            verified += 1
        print(f"stock_worker_verified_receipt_lines={verified}", flush=True)
        raise
    mount = lines[3].decode("ascii").removeprefix("boot data mount=")
    timing = lines[4].decode("ascii").rsplit(" ", 1)[1]
    print(
        f"stock_worker_exit=0 stock_version=0.160.0 isolation=Advertised library_mount={mount} {timing} "
        f"archive_sha256={STOCK_ARCHIVE_DIGEST} executable_sha256={STOCK_DIGEST}"
        " private_home=outside_system_temp identity_rechecks=passed"
        + (STARTUP_RECEIPT_SUFFIX if startup else ""),
        flush=True,
    )


def require_absent(*paths):
    for path in paths:
        try:
            path.lstat()
        except FileNotFoundError:
            continue
        raise RuntimeError("protected fixture location is occupied")


def prepare_layout(folder, installer):
    previous = folder / "previous_fixture.py"
    repo = Path(__file__).resolve().parent.parent
    previous.write_bytes(read_git_object(repo, installer["PREVIOUS_FIXTURE"]))
    previous.chmod(0o644)
    marker = runpy.run_path(str(previous))
    compile_c = marker["compile_c"]
    helper = compile_c(folder, "inspect-fd", marker["FD_CHECK"])
    helper.chmod(0o755)
    return compile_c


@contextmanager
def protected_installation(installer, binary, digest):
    managed_root, store, moved_root = (installer[key] for key in ("ROOT", "STORE", "MOVED_ROOT"))
    root = installer["root"]
    require_absent(managed_root, moved_root)
    with ExitStack() as cleanup:
        root("/bin/mkdir", "-m", "0755", managed_root)
        cleanup.callback(root, "/bin/rmdir", managed_root)
        root("/bin/mkdir", "-m", "0755", store)
        cleanup.callback(root, "/bin/rmdir", store)
        version = installer["install_marker"](binary, digest)
        cleanup.callback(root, "/bin/rmdir", version)
        cleanup.callback(root, "/bin/rm", version / "codex")
        try:
            yield
        except (Exception, KeyboardInterrupt):
            # A failed or interrupted sudo call does not prove its descendants exited.
            cleanup.pop_all()
            raise

    require_absent(managed_root, moved_root)


def run_protected_marker(worker_script, uid):
    folder = worker_script.parent
    installer = runpy.run_path(str(worker_script))
    require_absent(installer["ROOT"], installer["MOVED_ROOT"])
    compile_c = prepare_layout(folder, installer)
    binary = compile_c(
        folder, "marker-A",
        '#include <stdio.h>\nint main(void) { puts("marker-A"); return 0; }\n',
    )
    digest = hashlib.sha256(binary.read_bytes()).hexdigest()
    try:
        with protected_installation(installer, binary, digest):
            run_worker(worker_script, uid, digest)
    except (Exception, KeyboardInterrupt):
        print("marker_cleanup=unconfirmed", flush=True)
        raise
    print("marker_cleanup=confirmed", flush=True)


def run_protected_stock(worker_script, uid, commit, startup=False):
    folder = worker_script.parent
    installer = runpy.run_path(str(worker_script))
    require_absent(installer["ROOT"], installer["MOVED_ROOT"])
    prepare_layout(folder, installer)

    repo = Path(__file__).resolve().parent.parent
    stock_script = folder / Path(STOCK_PATH).name
    stock_script.write_bytes(read_git_object(repo, f"{commit}:{STOCK_PATH}"))
    stock_script.chmod(0o644)
    if startup:
        for name in STARTUP_SCRIPTS:
            script = folder / name
            script.write_bytes(read_git_object(repo, f"{commit}:scripts/{name}"))
            script.chmod(0o644)
    stock = runpy.run_path(str(stock_script))
    if (stock["STOCK_DIGEST"], stock["STOCK_SIZE"], stock["ARCHIVE_DIGEST"]) != (
        STOCK_DIGEST, STOCK_BYTES, STOCK_ARCHIVE_DIGEST,
    ):
        raise RuntimeError("stock worker pin mismatch")
    private_parent = stock["PROBE_PARENT"]
    parent = private_parent.lstat()
    if (
        not stat.S_ISDIR(parent.st_mode) or parent.st_uid != 0
        or stat.S_IMODE(parent.st_mode) != 0o1777
        or private_parent.resolve(strict=True) != private_parent
    ):
        raise RuntimeError("stock probe scratch parent is unavailable")
    asset = stock["stage_asset"](folder)
    with ExitStack() as cleanup:
        outer = Path(tempfile.mkdtemp(prefix=stock["PROBE_PREFIX"], dir=private_parent))
        cleanup.callback(outer.rmdir)
        area = outer / "probe"
        area.mkdir(mode=0o700)
        cleanup.callback(area.rmdir)
        installer["root"]("/usr/sbin/chown", f"{uid}:{STAFF_GID}", area)
        outer.chmod(0o755)
        try:
            with protected_installation(installer, asset, STOCK_DIGEST):
                run_stock_worker(stock_script, uid, area, startup=startup)
                if startup:
                    require_absent(Path("/private/tmp") / f"codex-daemon-{uid}")
        except (Exception, KeyboardInterrupt):
            cleanup.pop_all()
            print("stock_cleanup=unconfirmed", flush=True)
            raise
    print("stock_cleanup=confirmed", flush=True)


def verified_fixture(commit):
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
    return script_path, script


def manage_account(commit, folder, stock, startup=False):
    script_path, _ = verified_fixture(commit)
    if folder.parent != Path("/private/tmp") or not folder.name.startswith("orkworks-2353-account-"):
        raise RuntimeError("manager scratch path is outside the fixture area")
    metadata = folder.lstat()
    if (
        not stat.S_ISDIR(metadata.st_mode)
        or stat.S_IMODE(metadata.st_mode) != 0o700
        or metadata.st_uid != os.geteuid()
        or any(folder.iterdir())
    ):
        raise RuntimeError("manager scratch directory is not private and empty")

    repo = script_path.parent.parent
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
    uid = archived["provision_account"](home)
    check_policy()
    run_worker(worker_script, uid)
    if stock:
        run_protected_stock(worker_script, uid, commit, startup=startup)
    else:
        run_protected_marker(worker_script, uid)
    delete_account(archived, home, uid)
    print(f"managed_uid={uid}", flush=True)


def run_phase(script, flag, request, timeout):
    # The child roles are dispatched over the controller's subprocess channel.
    launch = """
import json
import os
from pathlib import Path
import runpy
import sys

controller, request = json.load(sys.stdin)
if os.getppid() != controller:
    raise RuntimeError("fixture controller is not the parent process")
fixture = runpy.run_path(sys.argv[1])
if sys.argv[2] == "--manage-account":
    fixture["manage_account"](request[0], Path(request[1]), request[2], request[3])
elif sys.argv[2] == "--observe-target":
    print(" ".join(fixture["posix_lookup"](tuple(request))))
elif sys.argv[2] == "--verify-removal":
    sys.exit(0 if fixture["verify_removal"](Path(request[0]), request[1]) else 1)
else:
    raise RuntimeError("unknown fixture phase")
"""
    try:
        return subprocess.run(
            ["/usr/bin/python3", "-I", "-B", "-c", launch, str(script), flag],
            input=json.dumps([os.getpid(), request]), capture_output=True, text=True, timeout=timeout,
        )
    except (OSError, UnicodeError, subprocess.TimeoutExpired):
        raise RuntimeError(f"fixture phase {flag} did not complete") from None


def qualify_account(script, commit, folder, *, stock=False, startup=False):
    # subprocess.run waits for the managing process to exit before returning.
    managed = run_phase(script, "--manage-account", [commit, str(folder), stock, startup], 360)
    print(f"account_manager_exit={managed.returncode}", flush=True)
    lines = managed.stdout.splitlines()
    stage_log = (
        r"sudo_exit=-?[0-9]+ sudo_policy=(?:denied|privileges-present|unexpected)"
        r"|worker_exit=-?[0-9]+ worker_proof=unconfirmed"
        rf"|worker_exit=0 worker_uid=[1-9][0-9]{{0,9}} worker_gid={STAFF_GID} worker_scratch=passed"
        r"|marker_worker_exit=-?[0-9]+ marker_worker_proof=unconfirmed"
        rf"|{MARKER_WORKER_RECEIPT}|marker_cleanup=(?:confirmed|unconfirmed)"
        r"|stock_worker_exit=-?[0-9]+ stock_worker_proof=unconfirmed"
        rf"|{STOCK_WORKER_RECEIPT}(?:{STARTUP_RECEIPT_SUFFIX})?|stock_cleanup=(?:confirmed|unconfirmed)"
        r"|stock_worker_verified_receipt_lines=[0-9]{1,2}"
        r"|predelete_identity=confirmed|delete_exit=-?[0-9]+"
    )
    for line in lines:
        if re.fullmatch(stage_log, line):
            print(line, flush=True)
    receipt = re.fullmatch(r"managed_uid=([1-9][0-9]{0,9})", lines[-1]) if lines else None
    if managed.returncode or managed.stderr or receipt is None:
        raise RuntimeError("account manager exit or deletion proof was unconfirmed")
    uid = int(receipt[1])
    receipt_pattern = STOCK_WORKER_RECEIPT if stock else MARKER_WORKER_RECEIPT
    if startup:
        receipt_pattern += STARTUP_RECEIPT_SUFFIX
    worker_receipt = re.fullmatch(receipt_pattern, lines[2]) if len(lines) > 2 else None
    cleanup_receipt = "stock_cleanup=confirmed" if stock else "marker_cleanup=confirmed"
    expected = [
        "sudo_exit=0 sudo_policy=denied",
        f"worker_exit=0 worker_uid={uid} worker_gid={STAFF_GID} worker_scratch=passed",
        worker_receipt[0] if worker_receipt else None,
        cleanup_receipt,
        "predelete_identity=confirmed",
        "delete_exit=0",
        f"managed_uid={uid}",
    ]
    if uid > 0xFFFFFFFF or lines != expected:
        raise RuntimeError("account manager returned an invalid deletion receipt")

    home = folder / "standard-account-home"
    verified = run_phase(script, "--verify-removal", [str(home), uid], 10)
    print(f"removal_verifier_exit={verified.returncode}", flush=True)
    observation = verified.stdout.rstrip("\n")
    state = r"(?:absent|fixture|other|unavailable)"
    if re.fullmatch(
        rf"local_record_present=(?:False|True|None) home_present=(?:False|True|None) "
        rf"fresh_name={state} fresh_uid={state}", observation,
    ):
        print(observation, flush=True)
    if verified.returncode or verified.stderr or observation != CLEAR_REMOVAL:
        raise RuntimeError("fresh verifier did not confirm account removal")


def qualify(commit, *, stock=False, startup=False):
    if startup and not stock:
        raise RuntimeError("startup requires stock fixture mode")
    script_path, script = verified_fixture(commit)
    print(f"fixture_commit={commit} fixture_sha256={hashlib.sha256(script).hexdigest()}", flush=True)
    for command in (["/usr/bin/sw_vers"], ["/usr/bin/xcrun", "--sdk", "macosx", "--show-sdk-version"]):
        subprocess.run(command, stdin=subprocess.DEVNULL, check=True, timeout=10)

    with ExitStack() as scratch:
        folder = Path(tempfile.mkdtemp(prefix="orkworks-2353-account-", dir="/private/tmp"))
        scratch.callback(shutil.rmtree, folder)
        try:
            qualify_account(script_path, commit, folder, stock=stock, startup=startup)
        except (Exception, KeyboardInterrupt):
            scratch.pop_all()
            print("account cleanup unconfirmed; retained fixture scratch", flush=True)
            raise

    if startup:
        print("PASS Standard worker stock Codex paired startup and confirmed removal", flush=True)
    elif stock:
        print("PASS Standard worker stock Codex probes and confirmed removal", flush=True)
    else:
        print("PASS Standard worker protected marker, seven mutation denials, and confirmed removal", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commit", required=True, help="full approved fixture commit")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--stock", action="store_true", help="run the pinned stock Codex 0.160.0 probes")
    mode.add_argument("--startup", action="store_true", help="run the pinned stock startup isolation fixture")
    args = parser.parse_args()
    qualify(args.commit, stock=args.stock or args.startup, startup=args.startup)
