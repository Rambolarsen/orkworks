"""Fixed Codex 0.160.0 stock probes for the hosted Standard-account fixture."""

import hashlib
import os
from pathlib import Path
import platform
import re
import runpy
import selectors
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tarfile
import tempfile
import time


STORE = Path("/Library/OrkWorks/Codex")
PROBE_PARENT = Path("/Users/Shared")
PROBE_PREFIX = ".orkworks-2353-stock-"


class Denied(Exception):
    pass


def run(*cmd, **options):
    return subprocess.run(cmd, check=True, timeout=20, **options)


ASSET_ID = 604061152
ARCHIVE_URL = f"https://api.github.com/repos/openai/codex/releases/assets/{ASSET_ID}"
ARCHIVE_SIZE = 95_893_648
ARCHIVE_DIGEST = "07c3c7ca376a8f791115342f53138dda37e97cfa29b8125d0652d93784894b5d"
STOCK_SIZE = 241_555_024
STOCK_DIGEST = "112fae7a5a1223e673c8a1791d32338f37df8b527ff1159bb8adac6c4dbf1b4b"
PRODUCT = "codex-aarch64-apple-darwin"
CAP = 64 * 1024
TEAM_REQUIREMENT = (
    "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists"
    " and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    ' and certificate leaf[subject.OU] = "2DC432GLL2"'
)


def stage_asset(folder):
    if STOCK_SIZE > 256 * 1024 * 1024:
        raise Denied("executable-size-limit")
    archive = folder / "source.tar.gz"
    run("/usr/bin/curl", "--fail", "--silent", "--show-error", "--location",
        "--proto", "=https", "--proto-redir", "=https", "--max-time", "18",
        "--header", "Accept: application/octet-stream",
        "--max-filesize", str(ARCHIVE_SIZE), "--output", archive, ARCHIVE_URL)
    if archive.stat().st_size != ARCHIVE_SIZE:
        raise Denied("archive-shape-or-digest")
    with archive.open("rb") as compressed:
        archive_hash = hashlib.sha256()
        for chunk in iter(lambda: compressed.read(1024 * 1024), b""):
            archive_hash.update(chunk)
        if archive_hash.hexdigest() != ARCHIVE_DIGEST:
            raise Denied("archive-shape-or-digest")
    candidate = folder / PRODUCT
    with tarfile.open(archive, "r|gz") as tar:
        entry = tar.next()
        if entry is None or not entry.isfile() or (entry.name, entry.size) != (PRODUCT, STOCK_SIZE):
            raise Denied("archive-entry")
        h = hashlib.sha256()
        with tar.extractfile(entry) as reader, candidate.open("xb") as dest:
            remaining = STOCK_SIZE
            while remaining:
                chunk = reader.read(min(remaining, 1024 * 1024))
                if not chunk:
                    raise Denied("short-archive-entry")
                remaining -= len(chunk)
                h.update(chunk)
                dest.write(chunk)
        if h.hexdigest() != STOCK_DIGEST or tar.next() is not None:
            raise Denied("archive-executable-digest-or-extra-entry")
    return candidate


def open_checked(path, helper, layout):
    inspect_fd, identity, flags = (layout[key] for key in ("inspect_fd", "identity", "RFLAGS"))
    fd = os.open("/", flags | os.O_DIRECTORY)
    try:
        inspect_fd(fd, "/", helper, directory=True)
        boot = None
        for part in ("Library", "OrkWorks", "Codex", STOCK_DIGEST):
            next_fd = os.open(part, flags | os.O_DIRECTORY, dir_fd=fd)
            os.close(fd)
            fd = next_fd
            info, mount = inspect_fd(fd, part, helper, directory=True)
            if boot is None:
                boot = info.st_dev
                print(f"boot data mount={mount}", flush=True)
            elif info.st_dev != boot:
                raise Denied("mount-transition")
        executable = os.open("codex", flags, dir_fd=fd)
        try:
            before, _ = inspect_fd(executable, "codex", helper, directory=False)
            if before.st_dev != boot or before.st_size != STOCK_SIZE:
                raise Denied("pinned-file-size-or-volume")
            header = os.read(executable, 32)
            if len(header) != 32:
                raise Denied("mach-o-header")
            magic, cpu, _, kind, _, _, _, _ = struct.unpack("<8I", header)
            if (magic, cpu, kind) != (0xFEEDFACF, 0x0100000C, 2):
                raise Denied("mach-o-profile")
            os.lseek(executable, 0, os.SEEK_SET)
            t0 = time.monotonic()
            h = hashlib.sha256()
            remaining = STOCK_SIZE
            while remaining:
                chunk = os.read(executable, min(remaining, 1024 * 1024))
                if not chunk:
                    raise Denied("short-protected-executable")
                remaining -= len(chunk)
                h.update(chunk)
            if os.read(executable, 1) or h.hexdigest() != STOCK_DIGEST:
                raise Denied("pinned-file-digest")
            record = identity(before)
            verify_identity(path, executable, record, identity)
            print(f"verified protected executable sha256={STOCK_DIGEST} bytes={STOCK_SIZE} "
                  f"hash_ms={round((time.monotonic()-t0)*1000)}", flush=True)
            return executable, record
        except BaseException:
            os.close(executable)
            raise
    finally:
        os.close(fd)


def verify_identity(path, fd, record, identity):
    if identity(os.fstat(fd)) != record or identity(os.stat(path, follow_symlinks=False)) != record:
        raise Denied("executable-identity-changed")


def require_provenance(path):
    signature = subprocess.run(
        ["/usr/bin/codesign", "--verify", "--strict", "-R", "=" + TEAM_REQUIREMENT, path],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
    )
    if signature.returncode:
        diagnostic = signature.stderr.lower()
        classification = next((name for marker, name in [
            (b"no such file", "requirement-or-file-not-found"),
            (b"failed to satisfy", "requirement-unmet"),
            (b"does not satisfy", "requirement-unmet"),
            (b"invalid signature", "invalid-signature"),
            (b"modified", "signed-contents-modified"),
            (b"not signed", "missing-signature"),
            (b"revoked", "revoked"),
            (b"not trusted", "untrusted"),
        ] if marker in diagnostic), "unclassified")
        raise Denied(f"developer-id-assessment:{signature.returncode}:{classification}")
    print("PASS strict OpenAI Developer ID requirement", flush=True)
    notarization = subprocess.run(
        ["/usr/bin/codesign", "--verify", "--strict", "-R", "=notarized", "--check-notarization", path],
        stdin=subprocess.DEVNULL, capture_output=True, timeout=30,
    )
    if notarization.returncode:
        diagnostic = notarization.stderr.lower()
        classification = next((name for marker, name in [
            (b"not notarized", "ticket-not-proven"),
            (b"not notarised", "ticket-not-proven"),
            (b"failed to satisfy", "requirement-unmet"),
            (b"does not satisfy", "requirement-unmet"),
            (b"network", "network-error"),
            (b"revoked", "revoked"),
        ] if marker in diagnostic), "unclassified")
        raise Denied(f"standalone-notarization:{notarization.returncode}:{classification}")
    print("PASS exact standalone binary notarization", flush=True)
    direct_loads = run("/usr/bin/otool", "-L", path, capture_output=True, text=True)
    libs = [line.strip().split(" (", 1)[0] for line in direct_loads.stdout.splitlines()[1:]]
    if len(libs) != 15 or not all(lib.startswith(("/usr/lib/", "/System/Library/")) for lib in libs):
        raise Denied("direct-library-profile")
    print("PASS 15 platform library references", flush=True)


def require_group_gone(pid):
    try:
        os.killpg(pid, 0)
    except ProcessLookupError:
        return
    raise Denied("process-cleanup-unconfirmed")


def probe(path, flag, home, work):
    deadline = time.monotonic() + 3
    child = subprocess.Popen(
        [path, flag], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        env={"HOME": str(home), "LC_ALL": "C"}, cwd=work, start_new_session=True,
    )
    try:
        with selectors.DefaultSelector() as sel:
            for stream in (child.stdout, child.stderr):
                os.set_blocking(stream.fileno(), False)
                sel.register(stream, selectors.EVENT_READ, bytearray())
            data = {key.fileobj: key.data for key in sel.get_map().values()}
            while sel.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise Denied(f"{flag}:deadline")
                for key, _ in sel.select(remaining):
                    buf = key.data
                    chunk = os.read(key.fd, min(8192, CAP + 1 - len(buf)))
                    if not chunk:
                        sel.unregister(key.fileobj)
                    else:
                        buf.extend(chunk)
                        if len(buf) > CAP:
                            raise Denied(f"{flag}:stream-overflow")
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise Denied(f"{flag}:deadline")
        rc = child.wait(timeout=remaining)
    except BaseException:
        try:
            os.killpg(child.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        try:
            child.wait(timeout=2)
        except subprocess.TimeoutExpired:
            raise Denied(f"{flag}:process-cleanup-timeout") from None
        require_group_gone(child.pid)
        raise
    finally:
        # Popen's context-manager exit may wait without a timeout.
        child.stdout.close()
        child.stderr.close()
    require_group_gone(child.pid)
    if rc != 0:
        raise Denied(f"{flag}:nonzero-exit")
    return bytes(data[child.stdout]), bytes(data[child.stderr])


def check_version(stdout, stderr):
    if stdout not in {b"codex-cli 0.160.0", b"codex-cli 0.160.0\n"} or stderr:
        raise Denied("version-record-unexpected")


def prepare_workspace(area, uid, gid):
    if (
        area.parent.parent != PROBE_PARENT or area.name != "probe"
        or not area.parent.name.startswith(PROBE_PREFIX)
        or area.resolve(strict=True) != area
        or area.is_relative_to(Path(tempfile.gettempdir()).resolve(strict=True))
    ):
        raise Denied("probe-area-location")
    parent, child = area.parent.lstat(), area.lstat()
    if (
        not stat.S_ISDIR(parent.st_mode) or stat.S_IMODE(parent.st_mode) != 0o755
        or parent.st_uid in {0, uid}
        or not stat.S_ISDIR(child.st_mode) or stat.S_IMODE(child.st_mode) != 0o700
        or (child.st_uid, child.st_gid) != (uid, gid) or any(area.iterdir())
    ):
        raise Denied("probe-area-ownership")
    home, workspace = area / "home", area / "workspace"
    home.mkdir(mode=0o700)
    workspace.mkdir(mode=0o700)
    print("PASS private fixture home outside system temporary root", flush=True)
    return home, workspace


def worker(folder, uid, gid, area, startup=False):
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise Denied("worker-platform")
    runpy.run_path(str(folder / "standard_account.py"))["worker"](folder, uid, gid, None)
    home, workspace = prepare_workspace(area, uid, gid)
    layout = runpy.run_path(str(folder / "previous_fixture.py"))
    target = STORE / STOCK_DIGEST / "codex"
    fd, record = open_checked(target, folder / "inspect-fd", layout)
    identity = layout["identity"]
    try:
        require_provenance(target)
        verify_identity(target, fd, record, identity)
        stdout, stderr = probe(target, "--version", home, workspace)
        verify_identity(target, fd, record, identity)
        check_version(stdout, stderr)
        del stdout, stderr
        print("PASS parsed version=0.160.0", flush=True)

        verify_identity(target, fd, record, identity)
        stdout, stderr = probe(target, "--help", home, workspace)
        verify_identity(target, fd, record, identity)
        help_bytes = re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", stdout + b"\n" + stderr)
        if not any(line.split()[:1] == [b"--no-daemon"] for line in help_bytes.splitlines()):
            raise Denied("isolation-option-not-advertised")
        del stdout, stderr, help_bytes
        print("PASS isolation advertisement=Advertised", flush=True)
        if startup:
            fixture = runpy.run_path(str(folder / "qualify-protected-codex-hosted-startup.py"))
            fixture["run_startup"](
                target, home, workspace,
                lambda: verify_identity(target, fd, record, identity),
            )
    finally:
        os.close(fd)

    print("PASS protected identity rechecked around both probes", flush=True)
    # A failed probe can leave uncertain process state. Cleanup requires both receipts.
    shutil.rmtree(home)
    shutil.rmtree(workspace)
    print("PASS stock probe scratch removed", flush=True)


if __name__ == "__main__":
    if (len(sys.argv) not in {5, 6} or sys.argv[1] != "--worker"
            or (len(sys.argv) == 6 and sys.argv[5] != "--startup")):
        raise SystemExit("this fixture is dispatched by the hosted account manager")
    try:
        worker(Path(__file__).resolve().parent, int(sys.argv[2]), int(sys.argv[3]),
               Path(sys.argv[4]), startup=len(sys.argv) == 6)
    except Denied as exc:
        raise SystemExit(f"UNAVAILABLE: {exc}") from None
