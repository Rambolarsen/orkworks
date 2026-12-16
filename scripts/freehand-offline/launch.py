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
import selectors
import shutil
import subprocess
import sys
import time
from tempfile import TemporaryDirectory

KIT = Path(__file__).resolve().parent
sys.path.insert(0, str(KIT))
from edit_fixture import MODEL
from preview import CID_FILE, MAX_EXPORT, PreviewError, prepare, reserve, show_patch

IID = KIT / "image.iid"
REVISION = "1abb49f5f7d4bf69e62a0f84397bcd0434687c2e"
RECIPE_LABEL = "io.orkworks.freehand-offline-recipe"
RECIPE_FILES = ("Containerfile", "edit_fixture.py", "guest.py")
CONNECTION = "podman-machine-default"
SAFE_PATH = "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
IMAGE_ID = re.compile(r"sha256:[0-9a-f]{64}")
GUEST_ENTRY = ("/opt/freehand/.venv/bin/python", "-I", "-B", "-u", "/opt/orkworks-fixture/guest.py")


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


def container_args(image, mode, name, *, cidfile=None):
    args = [
        "run", "--rm", "--name", name, "--pull=never", "--network=none", "--no-hosts",
        "--image-volume=ignore", "--http-proxy=false", "--cap-drop=ALL",
        "--security-opt=no-new-privileges", "--read-only", "--tmpfs=/pilot:rw,mode=1777",
        # Mask the VM's default secrets mount without touching its configuration.
        "--tmpfs=/run/secrets:ro,mode=755",
        "--user=65532:65532", "--workdir=/pilot", "--env=HOME=/pilot", "--env=FREEHAND_HOME=/pilot/freehand",
        "--env=TERM=xterm-256color", "--memory=512m", "--pids-limit=64",
    ]
    if mode in {"interactive", "preview"}:
        args.extend(["-it", "--sig-proxy=true"])
    if cidfile is not None:
        args.extend(["--cidfile", str(cidfile)])
    guest_args = [mode, name] if mode == "preview" else [mode]
    return args + ["--entrypoint=/usr/bin/timeout", image, "--kill-after=5s", "180s", *GUEST_ENTRY, *guest_args]


def bounded_preview(command, environment, timeout=8):
    deadline = time.monotonic() + timeout
    with subprocess.Popen(command, env=environment, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as process, selectors.DefaultSelector() as selector:
        try:
            selector.register(process.stdout, selectors.EVENT_READ)
            result = bytearray()
            while len(result) <= MAX_EXPORT:
                remaining = deadline - time.monotonic()
                if remaining <= 0 or not selector.select(remaining):
                    raise PreviewError("The fixture preview timed out.")
                chunk = os.read(process.stdout.fileno(), MAX_EXPORT + 1 - len(result))
                if not chunk:
                    if process.wait(timeout=max(0, deadline - time.monotonic())):
                        raise PreviewError("The fixture closed or the fixed test did not pass.")
                    return bytes(result)
                result.extend(chunk)
            raise PreviewError("The guest preview exceeded the response limit.")
        finally:
            if process.poll() is None:
                process.kill()


def export_preview(podman, connection, environment, guest_id, name, image):
    fields = podman("container", "inspect", guest_id, "--format", "{{.Id}} {{.Image}} {{.State.Running}}").split()
    if (len(fields) != 3 or fields[0] != guest_id
            or fields[1].removeprefix("sha256:") != image.removeprefix("sha256:") or fields[2] != "true"):
        raise PreviewError("The recorded preview guest is unavailable.")
    return bounded_preview([*connection, "exec", guest_id, *GUEST_ENTRY, "export", name], environment)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--build", action="store_true", help="Build the pinned guest image separately")
    group.add_argument("--check", action="store_true", help="Check rootless Podman and the local image")
    group.add_argument("--verify-fixture", action="store_true", help="Verify the offline provider and edit components")
    group.add_argument("--prepare-preview", action="store_true", help="Create a disposable fixture checkout")
    group.add_argument("--show-preview", action="store_true", help="Import the verified fixture edit into this checkout")
    group.add_argument("--model", choices=[MODEL], help="Fixture model label for the OrkWorks command template")
    parser.add_argument("--preview-session", action="store_true", help="Launch in a prepared fixture checkout")
    options = parser.parse_args()
    noninteractive = (options.build or options.check or options.verify_fixture
                      or options.prepare_preview or options.show_preview)
    if options.preview_session and noninteractive:
        parser.error("--preview-session requires an interactive launch.")
    if not noninteractive and not (sys.stdin.isatty() and sys.stdout.isatty()):
        parser.error("An interactive Freehand fixture needs a terminal.")
    mode = "preview" if options.preview_session else "interactive"
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("This kit requires Apple Silicon macOS.")
    if options.prepare_preview:
        try:
            print(prepare())
        except (OSError, subprocess.SubprocessError) as error:
            parser.exit(1, f"The preview checkout could not be prepared ({type(error).__name__}).\n")
        return 0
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
            elif options.show_preview:
                show_patch(Path.cwd(), image, lambda guest_id, name, pinned: export_preview(
                    podman, connection, environment, guest_id, name, pinned))
                print("Verified fixture patch is ready in OrkWorks Changes.")
            else:
                work = Path.cwd()
                name = reserve(work) if options.preview_session else "ow-freehand-offline-" + secrets.token_hex(8)
                if options.verify_fixture:
                    podman(*container_args(image, "components", name), timeout=45, capture=False)
                else:
                    print(f"Freehand fixture container {name}", flush=True)
                    cidfile = work.parent / CID_FILE if options.preview_session else None
                    arguments = container_args(image, mode, name, cidfile=cidfile)
                    os.execve(executable, [*connection, *arguments], environment)
    except (PilotError, PreviewError) as error:
        parser.exit(1, f"{error}\n")
    except subprocess.CalledProcessError as error:
        detail = (error.stderr or "").strip()
        parser.exit(1, f"Freehand kit command ended with status {error.returncode}. {detail}\n")
    except (OSError, KeyError, TypeError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"The Freehand kit encountered {type(error).__name__}.\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
