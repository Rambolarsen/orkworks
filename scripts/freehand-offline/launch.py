#!/usr/bin/python3 -I
"""Build and launch the experimental offline Freehand fixture on Apple Silicon."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import pwd
import re
import secrets
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

KIT = Path(__file__).resolve().parent
sys.path.insert(0, str(KIT))
from edit_fixture import MODEL

IID = KIT / "image.iid"
REVISION = "1abb49f5f7d4bf69e62a0f84397bcd0434687c2e"
RECIPE_LABEL = "io.orkworks.freehand-offline-recipe"
RECIPE_FILES = ("Containerfile", "edit_fixture.py", "guest.py")
CONNECTION = "podman-machine-default"
SAFE_PATH = "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
IMAGE_ID = re.compile(r"sha256:[0-9a-f]{64}")


class PilotError(RuntimeError):
    pass


def run(arguments, environment, timeout, *, capture=True):
    return subprocess.run(arguments, env=environment, timeout=timeout, check=True, text=True,
                          capture_output=capture).stdout


def recipe_digest():
    stamp = hashlib.sha256(REVISION.encode("ascii"))
    for name in RECIPE_FILES:
        stamp.update(name.encode("ascii") + b"\0")
        stamp.update(hashlib.sha256((KIT / name).read_bytes()).digest())
    return stamp.hexdigest()


def require_rootless(podman):
    try:
        settings = podman("info", "--format", "{{.Host.Security.Rootless}} {{.Host.OS}} {{.Host.Arch}}").split()
    except subprocess.SubprocessError as error:
        raise PilotError(f"Start the existing rootless Podman machine {CONNECTION} first.") from error
    if settings != ["true", "linux", "arm64"]:
        raise PilotError("The Podman connection must be rootless Linux arm64.")


def require_image(podman, receipt, recipe):
    try:
        identifier = receipt.read_text().strip()
    except FileNotFoundError as error:
        raise PilotError("The pinned image receipt is missing. Run launch.py --build first.") from error
    if not IMAGE_ID.fullmatch(identifier):
        raise PilotError("Invalid local image receipt. Rebuild the offline image.")
    try:
        image, = json.loads(podman("image", "inspect", identifier))
    except (subprocess.SubprocessError, ValueError) as error:
        raise PilotError("The pinned image is unavailable or unreadable in this Podman connection.") from error
    if (image["Id"].removeprefix("sha256:") != identifier.removeprefix("sha256:")
            or image["Os"] != "linux" or image["Architecture"] != "arm64"
            or (image.get("Labels") or {}).get(RECIPE_LABEL) != recipe):
        raise PilotError("The image was built for a different platform or kit recipe. Rebuild it.")
    return identifier


def build_image(podman, recipe):
    with TemporaryDirectory(prefix="orkworks-freehand-build-") as temporary:
        work = Path(temporary)
        context = work / "context"
        context.mkdir()
        source = work / "source"
        receipt = work / "image.iid"
        git_env = {"PATH": SAFE_PATH, "HOME": str(work), "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0"}
        run(["/usr/bin/git", "init", "-q", str(source)], git_env, 12)
        run(["/usr/bin/git", "-C", str(source), "fetch", "--no-tags", "--depth=1",
             "https://github.com/microsoft/FreeHand.git", REVISION], git_env, 120)
        fetched = run(["/usr/bin/git", "-C", str(source), "rev-parse", "FETCH_HEAD"], git_env, 12).strip()
        if fetched != REVISION:
            raise PilotError("The fetched Freehand commit did not match the pinned revision.")
        run(["/usr/bin/git", "-C", str(source), "archive", "--output", str(context / "freehand.tar"), fetched],
            git_env, 30)
        for name in RECIPE_FILES:
            shutil.copyfile(KIT / name, context / name)
        podman("build", "--platform=linux/arm64", "--pull=missing", "--iidfile", str(receipt),
               "--label", f"{RECIPE_LABEL}={recipe}", str(context), timeout=600, capture=False)
        identifier = require_image(podman, receipt, recipe)
        # Publish only a completed image ID. Concurrent builds each get their own temporary name.
        temporary_receipt = IID.with_name(f".image-{secrets.token_hex(8)}.iid")
        try:
            with temporary_receipt.open("x") as pending:
                pending.write(identifier + "\n")
            temporary_receipt.replace(IID)
        finally:
            temporary_receipt.unlink(missing_ok=True)
    print(f"Built the offline Freehand image {identifier}")


def container_args(image, mode, name):
    args = [
        "run", "--rm", "--name", name, "--pull=never", "--network=none", "--no-hosts",
        "--image-volume=ignore", "--http-proxy=false", "--cap-drop=ALL",
        "--security-opt=no-new-privileges", "--read-only", "--tmpfs=/pilot:rw,mode=1777",
        # Mask the VM's default secrets mount without touching its configuration.
        "--tmpfs=/run/secrets:ro,mode=755",
        "--user=65532:65532", "--workdir=/pilot", "--env=HOME=/pilot", "--env=FREEHAND_HOME=/pilot/freehand",
        "--env=TERM=xterm-256color", "--memory=512m", "--pids-limit=64",
    ]
    if mode == "interactive":
        args.extend(["-it", "--sig-proxy=true"])
    return args + ["--entrypoint=/usr/bin/timeout", image, "--kill-after=5s", "180s",
                   "/opt/freehand/.venv/bin/python", "-I", "-B", "-u", "/opt/orkworks-fixture/guest.py", mode]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--build", action="store_true", help="Build the pinned guest image separately")
    group.add_argument("--check", action="store_true", help="Check rootless Podman and the local image")
    group.add_argument("--verify-fixture", action="store_true", help="Verify the offline provider and edit components")
    group.add_argument("--model", choices=[MODEL], help="Fixture model label for the OrkWorks command template")
    options = parser.parse_args()
    mode = "components" if options.verify_fixture else "interactive"
    if (not (options.build or options.check or options.verify_fixture)
            and not (sys.stdin.isatty() and sys.stdout.isatty())):
        parser.error("An interactive Freehand fixture needs a terminal.")
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("This kit requires Apple Silicon macOS.")
    executable = shutil.which("podman", path=SAFE_PATH)
    if executable is None:
        parser.error("Install Podman before using the kit.")
    connection = [executable, "--connection", CONNECTION]
    # Keep workspace metadata, proxies and account credentials out of Podman and the guest.
    environment = {"PATH": SAFE_PATH, "HOME": pwd.getpwuid(os.getuid()).pw_dir, "TERM": "xterm-256color"}

    def podman(*arguments, timeout=12, capture=True):
        return run([*connection, *arguments], environment, timeout, capture=capture)

    try:
        require_rootless(podman)
        recipe = recipe_digest()
        if options.build:
            build_image(podman, recipe)
        else:
            image = require_image(podman, IID, recipe)
            if options.check:
                print("Rootless Linux arm64 connection and pinned Freehand image verified.")
            else:
                name = "ow-freehand-offline-" + secrets.token_hex(8)
                arguments = container_args(image, mode, name)
                if options.verify_fixture:
                    podman(*arguments, timeout=45, capture=False)
                else:
                    print(f"Freehand fixture container {name}", flush=True)
                    os.execve(executable, [*connection, *arguments], environment)
    except PilotError as error:
        parser.exit(1, f"{error}\n")
    except subprocess.CalledProcessError as error:
        detail = (error.stderr or "").strip()
        parser.exit(1, f"Freehand kit command ended with status {error.returncode}. {detail}\n")
    except (OSError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"The Freehand kit encountered {type(error).__name__}.\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
