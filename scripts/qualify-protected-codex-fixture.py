"""One-time native fixture for ADR 0127. Runs only on an ephemeral host."""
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
LIMIT = 256 * 1024 * 1024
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


def checked_marker(digest, helper):
    if not re.fullmatch("[0-9a-f]{64}", digest):
        raise Denied("digest-syntax")
    path = STORE / digest / "codex"
    parent = os.open("/", RFLAGS | os.O_DIRECTORY)
    fd = None
    try:
        inspect_fd(parent, "/", helper, directory=True)
        library_device = None
        for part in ("Library", "OrkWorks", "Codex", digest):
            try:
                child = os.open(part, RFLAGS | os.O_DIRECTORY, dir_fd=parent)
            except OSError as exc:
                raise Denied(f"directory-open:{part}") from exc
            os.close(parent)
            parent = child
            info, mount = inspect_fd(parent, part, helper, directory=True)
            if part == "Library":
                library_device = info.st_dev
                print(f"Library boot-volume view: {mount}", flush=True)
            elif info.st_dev != library_device:
                raise Denied("managed-mount-transition")
        try:
            fd = os.open("codex", RFLAGS, dir_fd=parent)
        except OSError as exc:
            raise Denied("file-open") from exc
        before, _ = inspect_fd(fd, "codex", helper, directory=False)
        if before.st_dev != library_device or not 16 <= before.st_size <= LIMIT:
            raise Denied("file-volume-or-size")
        header = os.read(fd, 16)
        if len(header) != 16:
            raise Denied("short-header")
        magic, cpu, _, kind = struct.unpack("<4I", header)
        if (magic, cpu, kind) != (0xFEEDFACF, 0x0100000C, 2):
            raise Denied("mach-o")
        hashed = hashlib.sha256(header)
        remaining = before.st_size - len(header)
        while remaining:
            data = os.read(fd, min(remaining, 64 * 1024))
            if not data:
                raise Denied("short-read")
            hashed.update(data)
            remaining -= len(data)
        if os.read(fd, 1) or hashed.hexdigest() != digest:
            raise Denied("digest")
        expected = identity(before)
        if (identity(os.fstat(fd)) != expected or
                identity(os.stat(path, follow_symlinks=False)) != expected):
            raise Denied("prelaunch-identity")
        # These inputs are the two source-built marker executables only.
        out = subprocess.run(
            [path, "--fixture-marker"], stdin=subprocess.DEVNULL, capture_output=True,
            env={}, cwd=STORE, check=True, timeout=3, text=True,
        )
        if (identity(os.fstat(fd)) != expected or
                identity(os.stat(path, follow_symlinks=False)) != expected):
            raise Denied("postlaunch-identity")
        return out.stdout.strip()
    finally:
        if fd is not None:
            os.close(fd)
        os.close(parent)


def must_deny_syscall(label, operation):
    try:
        operation()
    except OSError as exc:
        if exc.errno not in {errno.EACCES, errno.EPERM, errno.EROFS}:
            raise
        print(f"PASS unprivileged {label}: errno={exc.errno}", flush=True)
        return
    raise AssertionError(f"unexpected success: {label}")


def must_deny_layout(label, digest, helper, prefix):
    try:
        checked_marker(digest, helper)
    except Denied as exc:
        if not str(exc).startswith(prefix):
            raise
        print(f"PASS layout {label}: {exc}", flush=True)
        return
    raise AssertionError(f"unexpected launch: {label}")


def provision(binary, digest, stage):
    root("/bin/mkdir", "-m", "0700", stage)
    root("/usr/bin/install", "-o", "root", "-g", "wheel", "-m", "0555", binary, stage / "codex")
    root("/bin/chmod", "0755", stage)
    # The fixture has one trusted installer and both targets must be absent.
    if os.path.lexists(STORE / digest):
        raise AssertionError("fixture destination exists")
    root("/bin/mv", "-n", stage, STORE / digest)
    if stage.exists():
        raise AssertionError("fixture was not published")


def main():
    if platform.system() != "Darwin" or platform.machine() != "arm64" or os.geteuid() == 0:
        raise SystemExit("requires an unprivileged macOS arm64 fixture process")
    if os.environ.get("GITHUB_ACTIONS") != "true" or os.path.lexists(ROOT):
        raise SystemExit("requires an ephemeral runner with no OrkWorks installation")
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        helper = compile_c(folder, "inspect-fd", FD_CHECK)
        markers = []
        for value in ("A", "B"):
            code = '#include <stdio.h>\nint main(void) { puts("marker-' + value + '"); return 0; }\n'
            binary = compile_c(folder, "marker-" + value, code)
            markers.append((binary, hashlib.sha256(binary.read_bytes()).hexdigest(), value))
        root("/bin/mkdir", "-m", "0755", ROOT)
        paths = []
        try:
            root("/bin/mkdir", "-m", "0755", STORE)
            first_identity = None
            for binary, digest, value in markers:
                stage = STORE / (".stage-" + value)
                paths += [stage, STORE / digest]
                provision(binary, digest, stage)
                got = checked_marker(digest, helper)
                assert got == f"marker-{value}", got
                if value == "A":
                    first_identity = identity(os.stat(STORE / digest / "codex"))
                print(f"PASS exact protected marker {value} sha256={digest}", flush=True)
            binary_a, digest_a, _ = markers[0]
            binary_b, _, _ = markers[1]
            version = STORE / digest_a
            target = version / "codex"
            assert checked_marker(digest_a, helper) == "marker-A"
            assert identity(os.stat(STORE / digest_a / "codex")) == first_identity
            print("PASS both versions coexist with the first object available", flush=True)
            must_deny_syscall("open executable for writing", lambda: os.close(os.open(target, os.O_WRONLY)))
            must_deny_syscall("chmod executable", lambda: os.chmod(target, 0o755))
            acl_write = subprocess.run(["/bin/chmod", "+a", "everyone allow write", target],
                                       capture_output=True, text=True, timeout=3)
            assert acl_write.returncode != 0 and "not permitted" in acl_write.stderr.lower(), acl_write.stderr
            print("PASS unprivileged ACL edit denied", flush=True)
            must_deny_syscall("rename executable", lambda: os.rename(target, version / "moved"))
            must_deny_syscall("delete executable", lambda: os.unlink(target))
            must_deny_syscall("replace version parent", lambda: os.rename(version, STORE / "moved"))
            must_deny_syscall("replace managed root", lambda: os.rename(ROOT, Path("/Library/OrkWorks-fixture-moved")))

            root("/bin/chmod", "0775", version)
            must_deny_layout("group writable parent", digest_a, helper, "directory-mode")
            root("/bin/chmod", "0755", version)
            root("/bin/chmod", "+a", "everyone allow write", target)
            must_deny_layout("extended ACL", digest_a, helper, "inspect:codex:8")
            root("/bin/chmod", "-N", target)
            root("/usr/sbin/chown", str(os.getuid()), target)
            must_deny_layout("non-root executable", digest_a, helper, "owner")
            root("/usr/sbin/chown", "root:wheel", target)
            root("/bin/rm", target)
            must_deny_layout("missing executable", digest_a, helper, "file-open")
            root("/bin/ln", "-s", binary_a, target)
            must_deny_layout("linked executable", digest_a, helper, "file-open")
            root("/bin/rm", target)
            root("/usr/bin/mkfifo", "-m", "0555", target)
            must_deny_layout("FIFO at executable path", digest_a, helper, "file-type-links-or-mode")
            root("/bin/rm", target)
            script = folder / "wrapper"
            script.write_bytes(b"#!/bin/sh\nprintf unexpected-wrapper\\n\n")
            root("/usr/bin/install", "-o", "root", "-g", "wheel", "-m", "0555", script, target)
            must_deny_layout("script wrapper", digest_a, helper, "mach-o")
            root("/bin/rm", target)
            root("/usr/bin/install", "-o", "root", "-g", "wheel", "-m", "0555", binary_b, target)
            must_deny_layout("other binary under old digest", digest_a, helper, "digest")
        finally:
            for path in paths:
                if os.path.lexists(path / "codex"):
                    root("/bin/rm", path / "codex")
                if path.exists():
                    root("/bin/rmdir", path)
            if STORE.exists():
                root("/bin/rmdir", STORE)
            root("/bin/rmdir", ROOT)
            print("PASS owned fixture installation removed", flush=True)


if __name__ == "__main__":
    main()
