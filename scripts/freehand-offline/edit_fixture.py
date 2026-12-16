"""The disposable repository, exact diff, and single allowed tool call."""
import hashlib
import re
import subprocess
from threading import Lock

MESSAGE = "message.txt"
DRAFT = b"draft\n"
APPROVED = b"approved\n"
CONTROL = b"keep\n"

MODEL = "gpt-5.2"
PROMPT = "Change message.txt from draft to approved. Leave the rest of the fixture alone."
REPLY = "Freehand applied the fixture edit."
TOOL_ARGS = {"command": "printf '%s\\n' approved > message.txt",
             "description": "Update the fixture message", "timeout_s": 5}


class EditFailure(RuntimeError):
    pass


def git(work, *args):
    return subprocess.run(
        ["/usr/bin/git", "-c", "core.hooksPath=/dev/null", "-c", "core.fileMode=true", *args], cwd=work,
        env={"PATH": "/usr/bin:/bin", "HOME": str(work.parent),
             "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_OPTIONAL_LOCKS": "0", "LANG": "C"},
        capture_output=True, check=True, timeout=8,
    ).stdout


def status(work):
    return git(work, "status", "--porcelain=v1", "--untracked-files=all", "--ignored")


def init_repo(work):
    work.mkdir(mode=0o700)
    git(work, "init", "-q", "--template=", "--object-format=sha1")
    for name, contents in ((MESSAGE, DRAFT), ("control.txt", CONTROL)):
        target = work / name
        target.write_bytes(contents)
        target.chmod(0o644)
    git(work, "add", "message.txt", "control.txt")
    git(work, "-c", "user.name=Offline Pilot", "-c", "user.email=pilot@invalid",
        "commit", "-q", "-m", "Create synthetic fixture")


def verify_edit(work):
    def blob(text):
        prefix = f"blob {len(text)}\0".encode("ascii")
        return hashlib.sha1(prefix + text).hexdigest()[:7]

    old, new = blob(DRAFT), blob(APPROVED)
    expected = (
        "diff --git a/message.txt b/message.txt\n"
        f"index {old}..{new} 100644\n"
        "--- a/message.txt\n"
        "+++ b/message.txt\n"
        "@@ -1 +1 @@\n"
        "-draft\n"
        "+approved\n"
    ).encode("ascii")
    actual = git(work, "diff", "--no-ext-diff", "--no-color", "--no-renames", "--abbrev=7", "--unified=0")
    if status(work) != b" M message.txt\n" or actual != expected:
        raise EditFailure("Unexpected Git status or diff")
    return "message.txt"


def guard_tool(work, native):
    lock = Lock()
    consumed = False

    def run(agent, args, index):
        nonlocal consumed
        with lock:
            if (consumed or args != TOOL_ARGS or index != 1 or agent.cfg.get("workdir") != str(work)
                    or status(work)):
                raise EditFailure("Tool call outside the single-edit fixture")
            consumed = True
        result = native(agent, args, index)
        if not re.fullmatch(r"\[exit 0, \d+\.\ds\]", result):
            raise EditFailure("Freehand's fixture command failed")
        return result

    return run
