"""One-time native stock Codex 0.172.0 fixture under ADR 0127."""
import errno
import hashlib
import os
from pathlib import Path
import platform
import re
import stat
import struct
import subprocess
import tempfile

ROOT = Path("/Library/OrkWorks")
STORE = ROOT / "Codex"
RFLAGS = (os.O_RDONLY | os.O_CLOEXEC | os.O_NOFOLLOW | os.O_NONBLOCK
          if platform.system() == "Darwin" else 0)

# Compile against the runner's actual SDK instead of copying a statfs ABI.
FD_CHECK = r"""
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/acl.h>
#include <sys/mount.h>

int main(int argc, char **argv) {
    if (argc != 2) return 5;
    int fd = atoi(argv[1]);
    struct statfs fs;
    if (fstatfs(fd, &fs) < 0) return 6;
    if (!(fs.f_flags & MNT_LOCAL) ||
        (fs.f_flags & (MNT_IGNORE_OWNERSHIP | MNT_REMOVABLE | MNT_NOEXEC)))
        return 7;
    acl_t acl = acl_get_fd_np(fd, ACL_TYPE_EXTENDED);
    if (acl == NULL) {
        if (errno != ENOENT) return 8;
    } else {
        acl_entry_t entry;
        int rv = acl_get_entry(acl, ACL_FIRST_ENTRY, &entry);
        int empty = rv < 0 && errno == EINVAL;
        acl_free(acl);
        if (!empty) return 8;
    }
    printf("%s\t%s\n", fs.f_fstypename, fs.f_mntonname);
    return 0;
}
"""


def run(*cmd, **kw):
    return subprocess.run(cmd, check=True, timeout=20, **kw)


def root(*cmd):
    run("/usr/bin/sudo", "-n", *cmd)


def compile_c(folder, name, source):
    src = folder / (name + ".c")
    dst = folder / name
    src.write_text(source, encoding="utf-8")
    run("/usr/bin/xcrun", "clang", "-Wall", "-Wextra", "-Werror", str(src), "-o", str(dst))
    return dst


class Denied(Exception):
    pass


def inspect_fd(fd, name, helper, *, directory):
    st = os.fstat(fd)
    mode = stat.S_IMODE(st.st_mode)
    if st.st_uid != 0:
        raise Denied("owner")
    if directory:
        if not stat.S_ISDIR(st.st_mode) or mode & 0o022:
            raise Denied("directory-mode")
    elif not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or mode != 0o555:
        raise Denied("file-type-links-or-mode")
    result = subprocess.run(
        [helper, str(fd)], pass_fds=(fd,), capture_output=True, text=True, timeout=3
    )
    if result.returncode:
        raise Denied(f"inspect:{name}:{result.returncode}")
    allowed = {"/", "/System/Volumes/Data"} if name in {"/", "Library"} else {"/System/Volumes/Data"}
    filesystem, mount = result.stdout.rstrip("\n").split("\t")
    if filesystem != "apfs" or mount not in allowed:
        raise Denied(f"mount:{name}:{filesystem}:{mount}")
    return st, mount


def identity(st):
    return (
        st.st_dev, st.st_ino, st.st_uid, st.st_mode, st.st_nlink,
        st.st_size, st.st_mtime_ns, st.st_ctime_ns,
    )

import selectors
import signal
import tarfile
import time

ARCHIVE_URL = ("https://github.com/openai/codex/releases/download/rust-v0.172.0/"
               "codex-aarch64-apple-darwin.tar.gz")
ARCHIVE_SIZE = 120_160_776
ARCHIVE_DIGEST = "bd121f8abd6b28b3fc476da04a348e25a83e89eda19d39107f68f8e966053092"
STOCK_SIZE = 304_630_320
STOCK_DIGEST = "f30a99714dc984876864239ef60563949b1e21421a7c9180422f51fd39186bc6"
PRODUCT = "codex-aarch64-apple-darwin"
CAP = 64 * 1024
TEAM_REQUIREMENT = (
    "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists"
    " and certificate leaf[field.1.2.840.113635.100.6.1.13] exists"
    ' and certificate leaf[subject.OU] = "2DC432GLL2"'
)


def stage_asset(folder):
    archive = folder / "source.tar.gz"
    run("/usr/bin/curl", "--fail", "--silent", "--show-error", "--location",
        "--proto", "=https", "--proto-redir", "=https", "--max-time", "18",
        "--max-filesize", str(ARCHIVE_SIZE), "--output", archive, ARCHIVE_URL)
    with archive.open("rb") as compressed:
        if archive.stat().st_size != ARCHIVE_SIZE or hashlib.file_digest(compressed, "sha256").hexdigest() != ARCHIVE_DIGEST:
            raise Denied("archive-shape-or-digest")
    print(f"verified archive sha256={ARCHIVE_DIGEST}", flush=True)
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


def open_checked(path, helper):
    fd = os.open("/", RFLAGS | os.O_DIRECTORY)
    try:
        inspect_fd(fd, "/", helper, directory=True)
        boot = None
        for part in ("Library", "OrkWorks", "Codex", STOCK_DIGEST):
            next_fd = os.open(part, RFLAGS | os.O_DIRECTORY, dir_fd=fd)
            os.close(fd)
            fd = next_fd
            info, mount = inspect_fd(fd, part, helper, directory=True)
            if boot is None:
                boot = info.st_dev
                print(f"boot data mount={mount}", flush=True)
            elif info.st_dev != boot:
                raise Denied("mount-transition")
        executable = os.open("codex", RFLAGS, dir_fd=fd)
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
            verify_identity(path, executable, record)
            print(f"verified protected executable sha256={STOCK_DIGEST} bytes={STOCK_SIZE} "
                  f"hash_ms={round((time.monotonic()-t0)*1000)}", flush=True)
            return executable, record
        except BaseException:
            os.close(executable)
            raise
    finally:
        os.close(fd)


def verify_identity(path, fd, record):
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
    if len(libs) != 14 or not all(lib.startswith(("/usr/lib/", "/System/Library/")) for lib in libs):
        raise Denied("direct-library-profile")
    print("PASS 14 platform library references", flush=True)


def require_group_gone(pid):
    try:
        os.killpg(pid, 0)
    except ProcessLookupError:
        return
    raise Denied("process-cleanup-unconfirmed")


def probe(path, flag, home, work):
    deadline = time.monotonic() + 3
    env = {"HOME": str(home), "LC_ALL": "C"}
    with subprocess.Popen(
        [path, flag], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        env=env, cwd=work, start_new_session=True,
    ) as child, selectors.DefaultSelector() as sel:
        for stream in (child.stdout, child.stderr):
            os.set_blocking(stream.fileno(), False)
            sel.register(stream, selectors.EVENT_READ, bytearray())
        data = {key.fileobj: key.data for key in sel.get_map().values()}
        try:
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
            child.wait(timeout=2)
            require_group_gone(child.pid)
            raise
        require_group_gone(child.pid)
        if rc != 0:
            raise Denied(f"{flag}:nonzero-exit")
        return bytes(data[child.stdout]), bytes(data[child.stderr])


def check_version(stdout, stderr):
    if re.fullmatch(rb"codex-cli 0\.172\.0\r?\n?", stdout):
        stdout_kind = "expected-record"
    elif re.fullmatch(rb"codex 0\.172\.0\r?\n?", stdout):
        stdout_kind = "short-name-exact-version"
    elif re.fullmatch(rb"codex(?:-cli)? [0-9]+\.[0-9]+\.[0-9]+\r?\n?", stdout):
        stdout_kind = "other-numeric-version"
    else:
        stdout_kind = "other" if stdout else "empty"
    if not stderr:
        stderr_kind = "empty"
    elif b"WARNING: proceeding, even though we could not create PATH aliases:" in stderr:
        stderr_kind = "known-alias-warning"
    else:
        stderr_kind = "other"
    if stdout_kind != "expected-record" or stderr_kind != "empty":
        raise Denied(
            f"version-record-unexpected stdout={stdout_kind}:{len(stdout)} "
            f"stderr={stderr_kind}:{len(stderr)}"
        )


def main():
    if platform.system() != "Darwin" or platform.machine() != "arm64" or os.geteuid() == 0:
        raise SystemExit("requires an unprivileged macOS arm64 fixture process")
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.path.lexists(ROOT):
        raise SystemExit("requires an ephemeral runner with no OrkWorks installation")
    system_temp = Path(tempfile.gettempdir()).resolve(strict=True)
    account_home = Path.home().resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix=".orkworks-2353-", dir=account_home) as temp:
        folder = Path(temp).resolve(strict=True)
        if not folder.is_relative_to(account_home) or folder.is_relative_to(system_temp):
            raise Denied("fixture-home-under-system-temp")
        print("PASS private fixture home outside system temporary root", flush=True)
        home, work = folder / "home", folder / "workspace"
        home.mkdir(mode=0o700)
        work.mkdir(mode=0o700)
        helper = compile_c(folder, "inspect-fd", FD_CHECK)
        asset = stage_asset(folder)
        stage = STORE / ".fixture-stage"
        version = STORE / STOCK_DIGEST
        target = version / "codex"
        root("/bin/mkdir", "-m", "0755", ROOT)
        try:
            root("/bin/mkdir", "-m", "0755", STORE)
            root("/bin/mkdir", "-m", "0700", stage)
            root("/usr/bin/install", "-o", "root", "-g", "wheel", "-m", "0555", asset, stage / "codex")
            root("/bin/chmod", "0755", stage)
            root("/bin/mv", "-n", stage, version)
            if stage.exists():
                raise Denied("protected-version-unpublished")
            fd, record = open_checked(target, helper)
            try:
                require_provenance(target)
                verify_identity(target, fd, record)
                stdout, stderr = probe(target, "--version", home, work)
                verify_identity(target, fd, record)
                check_version(stdout, stderr)
                del stdout, stderr
                print("PASS parsed version=0.172.0", flush=True)
                stdout, stderr = probe(target, "--help", home, work)
                verify_identity(target, fd, record)
                help_bytes = re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", stdout + b"\n" + stderr)
                if not any(line.split()[:1] == [b"--no-daemon"] for line in help_bytes.splitlines()):
                    raise Denied("isolation-option-not-advertised")
                del stdout, stderr, help_bytes
                print("PASS isolation advertisement=Advertised", flush=True)
            finally:
                os.close(fd)
        finally:
            for path in (stage, version):
                if os.path.lexists(path / "codex"):
                    root("/bin/rm", path / "codex")
                if path.exists():
                    root("/bin/rmdir", path)
            if STORE.exists():
                root("/bin/rmdir", STORE)
            root("/bin/rmdir", ROOT)
            print("PASS protected fixture installation removed", flush=True)


if __name__ == "__main__":
    try:
        main()
    except Denied as exc:
        raise SystemExit(f"UNAVAILABLE: {exc}") from None
