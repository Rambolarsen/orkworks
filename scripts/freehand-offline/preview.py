"""Import the verified fixture edit into one disposable OrkWorks checkout."""

from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import stat
import subprocess
from tempfile import gettempdir

from edit_fixture import APPROVED, CONTROL, DRAFT, MESSAGE, git, init_repo, status

PREFIX = "orkworks-freehand-preview-"
RUN_NAME = re.compile(PREFIX + r"[0-9a-f]{32}")
MAX_EXPORT = 512
CID_FILE = "guest.cid"
CONTAINER_ID = re.compile(r"[0-9a-f]{64}")
DIRECTORY = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW


class PreviewError(RuntimeError):
    pass


def read_file(directory, name, limit, mode=None):
    with os.fdopen(os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory), "rb") as stream:
        info = os.fstat(stream.fileno())
        if (not stat.S_ISREG(info.st_mode) or info.st_nlink != 1
                or (mode is not None and stat.S_IMODE(info.st_mode) != mode)):
            raise PreviewError("The preview requires regular fixture files with their original modes.")
        result = stream.read(limit + 1)
        if len(result) > limit:
            raise PreviewError("A preview file exceeded the expected size.")
        return result


def identity(info):
    return [info.st_dev, info.st_ino]


def git_config(directory):
    git_dir = os.open(".git", DIRECTORY, dir_fd=directory)
    try:
        return hashlib.sha256(read_file(git_dir, "config", 4096)).hexdigest()
    finally:
        os.close(git_dir)


def prepare(parent=None):
    parent = Path(gettempdir()).resolve() if parent is None else parent.resolve()
    root = parent / (PREFIX + secrets.token_hex(16))
    root.mkdir(mode=0o700)
    work = root / "workspace"
    init_repo(work)
    directory = os.open(work, DIRECTORY)
    try:
        record = {
            "checkout": identity(os.fstat(directory)),
            "head": git(work, "rev-parse", "HEAD").decode("ascii").strip(),
            "branch": git(work, "symbolic-ref", "HEAD").decode("ascii").strip(),
            "config": git_config(directory),
        }
        (root / "baseline.json").write_text(json.dumps(record), encoding="utf-8")
        (root / "lock").touch(mode=0o600)
    finally:
        os.close(directory)
    return work


@contextmanager
def prepared(work):
    root = work.parent
    if work.name != "workspace" or not RUN_NAME.fullmatch(root.name) or work.resolve() != work:
        raise PreviewError("Open the exact checkout created by --prepare-preview.")
    try:
        root_fd = os.open(root, DIRECTORY)
        try:
            owner = os.fstat(root_fd)
            if owner.st_uid != os.getuid() or stat.S_IMODE(owner.st_mode) != 0o700:
                raise PreviewError("The preview directory must be private and owned by this user.")
            lock = os.open("lock", os.O_RDWR | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=root_fd)
            try:
                if not stat.S_ISREG(os.fstat(lock).st_mode):
                    raise PreviewError("The preview lock is invalid.")
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                directory = os.open("workspace", DIRECTORY, dir_fd=root_fd)
                try:
                    baseline = json.loads(read_file(root_fd, "baseline.json", 4096))
                    if not isinstance(baseline, dict):
                        raise PreviewError("The preview baseline record is invalid.")
                    yield root_fd, directory, baseline
                finally:
                    os.close(directory)
            finally:
                os.close(lock)
        finally:
            os.close(root_fd)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise PreviewError("The preview checkout or running fixture could not be verified.") from error


def verify_baseline(work, directory, expected):
    info = os.fstat(directory)
    if (identity(work.lstat()) != identity(info)
            or identity(info) != expected.get("checkout") or git_config(directory) != expected.get("config")
            or read_file(directory, MESSAGE, len(DRAFT), 0o644) != DRAFT
            or read_file(directory, "control.txt", len(CONTROL), 0o644) != CONTROL
            or git(work, "rev-parse", "HEAD").decode("ascii").strip() != expected.get("head")
            or git(work, "symbolic-ref", "HEAD").decode("ascii").strip() != expected.get("branch")
            or status(work)):
        raise PreviewError("The prepared preview baseline changed. Prepare a fresh checkout.")


def reserve(work):
    with prepared(work) as (root, directory, baseline):
        verify_baseline(work, directory, baseline)
        try:
            fd = os.open("launched", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=root)
        except FileExistsError as error:
            raise PreviewError("This preview already has a session. Prepare a fresh checkout.") from error
        os.close(fd)
        return work.parent.name


def unique_fields(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise PreviewError("The guest returned duplicate preview fields.")
    return result


def show_patch(work, image, read_guest):
    with prepared(work) as (root, directory, baseline):
        read_file(root, "launched", 0)
        try:
            os.stat("publication-started", dir_fd=root, follow_symlinks=False)
        except FileNotFoundError:
            pass
        else:
            raise PreviewError("This preview already reached publication. Review the checkout before starting a fresh run.")
        verify_baseline(work, directory, baseline)
        guest_id = read_file(root, CID_FILE, 65).decode("ascii").strip()
        if not CONTAINER_ID.fullmatch(guest_id):
            raise PreviewError("The preview has no verified guest ID.")
        name = work.parent.name
        output = read_guest(guest_id, name, image)
        if len(output) > MAX_EXPORT:
            raise PreviewError("The guest preview exceeded the response limit.")
        try:
            preview = json.loads(output.decode("utf-8"), object_pairs_hook=unique_fields)
        except (ValueError, RecursionError) as error:
            raise PreviewError("The guest returned an invalid preview.") from error
        if preview != {"run": name, "replacement": APPROVED.decode("ascii")}:
            raise PreviewError("The guest returned an unexpected fixture edit.")
        pending = ".freehand-preview-" + secrets.token_hex(16)
        # Git must see a clean checkout for revalidation, so stage the temp file
        # in the checkout's private parent and rename across the two directories.
        fd = os.open(pending, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=root)
        try:
            with os.fdopen(fd, "wb") as stream:
                stream.write(APPROVED)
                os.fchmod(stream.fileno(), 0o644)
                stream.flush()
                os.fsync(stream.fileno())
            verify_baseline(work, directory, baseline)
            receipt = os.open("publication-started", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600, dir_fd=root)
            os.close(receipt)
            try:
                os.replace(pending, MESSAGE, src_dir_fd=root, dst_dir_fd=directory)
            except OSError:
                os.unlink("publication-started", dir_fd=root)
                raise
        finally:
            try:
                os.unlink(pending, dir_fd=root)
            except FileNotFoundError:
                pass
