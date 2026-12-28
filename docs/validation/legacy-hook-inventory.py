"""Read-only metadata inventory for the legacy account-level Codex hook trace."""
import json
import os
from pathlib import Path
import stat
import sys
from contextlib import ExitStack

MAX_ENTRIES = 4096
TRACE = "report-harness-event-diagnostic.json"
LOCK = "report-harness-event-diagnostic.lock"
TEMP_PREFIX = ".report-harness-event-"


class Unavailable(Exception):
    pass


def redirected(info):
    # Windows junctions and other reparse points are not always symlinks.
    return stat.S_ISLNK(info.st_mode) or bool(getattr(info, "st_file_attributes", 0) & 0x400)


def check(info, directory):
    if redirected(info):
        raise Unavailable("redirect")
    if directory:
        if not stat.S_ISDIR(info.st_mode):
            raise Unavailable("unexpected-type")
    elif not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
        raise Unavailable("ambiguous-file")
    if os.name == "posix" and info.st_uid != os.geteuid():
        raise Unavailable("different-owner")


def category(name):
    folded = name.casefold()
    if folded == TRACE:
        return "trace"
    if folded == LOCK:
        return "lock"
    if folded.startswith(TEMP_PREFIX):
        return "possibleTemporary"
    return None


def scan(directory):
    files = {}
    with os.scandir(directory) as entries:
        for index, entry in enumerate(entries):
            if index >= MAX_ENTRIES:
                raise Unavailable("entry-limit")
            group = category(entry.name)
            if group is None:
                continue
            if os.name == "posix":
                info = os.stat(entry.name, dir_fd=directory, follow_symlinks=False)
            else:
                info = os.lstat(entry.path)
            check(info, False)
            files[entry.name] = (group, info.st_size, info.st_dev, info.st_ino,
                                 info.st_mtime_ns, info.st_ctime_ns)
    return files


def snapshot(home):
    if not home.is_absolute() or ".." in home.parts or home == Path(home.anchor):
        raise Unavailable("home-unavailable")
    # A missing home is an error. Only missing descendants can be a valid
    # empty observation. Never follow redirects into another account.
    for parent in reversed(home.parents):
        if redirected(parent.lstat()):
            raise Unavailable("redirect")
    with ExitStack() as stack:
        directory = None
        chain = []
        for path in (home, home / ".orkworks", home / ".orkworks" / "hook-scripts"):
            try:
                before = path.lstat()
            except FileNotFoundError:
                if path == home:
                    raise Unavailable("home-unavailable")
                break
            check(before, True)
            if os.name == "posix":
                flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
                directory = os.open(path if directory is None else path.name, flags, dir_fd=directory)
                stack.callback(os.close, directory)
                if not os.path.samestat(before, os.fstat(directory)):
                    raise Unavailable("changed")
            else:
                directory = path
            chain.append((path, before))
        if len(chain) == 3:
            files = scan(directory)
            if scan(directory) != files:
                raise Unavailable("changed")
        else:
            files = {}
        for path, before in chain:
            after = path.lstat()
            check(after, True)
            if not os.path.samestat(before, after) or before.st_mtime_ns != after.st_mtime_ns:
                raise Unavailable("changed")
        return files


def inspect_account(home):
    result = {"scope": "account", "removal": "blocked"}
    try:
        files = snapshot(home)
    except Unavailable as error:
        return dict(result, state="unavailable", reason=str(error))
    except (OSError, ValueError, NotImplementedError):
        return dict(result, state="unavailable", reason="inspection-failed")
    groups = {key: {"count": 0, "bytes": 0} for key in ("trace", "lock", "possibleTemporary")}
    for group, size, *_ in files.values():
        groups[group]["count"] += 1
        groups[group]["bytes"] += size
    return dict(result, state="observed" if files else "none-observed", groups=groups)


def main(args):
    if args:
        print("Read-only inventory accepts no arguments.", file=sys.stderr)
        return 2
    try:
        result = inspect_account(Path.home())
    except (RuntimeError, OSError):
        result = {"scope": "account", "removal": "blocked", "state": "unavailable",
                  "reason": "home-unavailable"}
    print(json.dumps(result, indent=2))
    return 1 if result["state"] == "unavailable" else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
