"""One orderly, offline Windows NTFS preflight on a disposable KVM runner."""

from contextlib import contextmanager
from hashlib import file_digest, sha256
import json
import os
from pathlib import Path, PureWindowsPath
import platform
import re
import secrets
import shutil
import socket
import stat
import subprocess
import sys
import tempfile
import time
from zipfile import ZipFile

import ntfs_hosted_wire as wire
from ntfs_hosted_guest import make_scratch

DISK_BYTES = 1 << 30
PYTHON_VERSION = "3.14.10"
WINDOWS_BUILD = 26300
WINDOWS_SHA256 = "bc3f24086ebadc94489066b5ad78089e2cf5c3491e90e790bb81a2b199c10e38"
PYTHON_SHA256 = "90905e64a840557d8c1bc4f5b74db3d7ee85e3ffb217611cac1c7813acea4159"
# Offsets within the hash-pinned Microsoft ISO, in 2,048-byte disc sectors.
ISO_SECTOR = 2048
EFI_BOOT_LBA_OFFSET = 22 * ISO_SECTOR + 96 + 8
EFI_PROMPT_LBA = 536
EFI_NOPROMPT_LBA = 3998066
EFI_BOOT_BYTES = 1474560
EFI_NOPROMPT_SHA256 = "bc1df11a9148b4e3b60b32095ca3dc5d400ca0d16e2b43d3a8a0282a9e66c4d5"
OVMF = Path("/usr/share/OVMF")
SOURCE = Path(__file__).resolve().parent
FIXTURE = (
    "ntfs_hosted_setup.ps1", "ntfs_hosted_guest.ps1", "ntfs_hosted_guest.py",
    "ntfs_hosted_wire.py", "ntfs_registry_durability.py",
    "ntfs_registry_durability_acl.py",
)


def valid_hex(value, length):
    return isinstance(value, str) and re.fullmatch(f"[0-9a-f]{{{length}}}", value) is not None


def exchange(peer, boot, previous=None):
    """Validate the guest transactions before acknowledging each held marker."""
    nonce, mode = boot["nonce"], boot["mode"]
    if mode not in ("publish", "recover", "exfat"):
        raise ValueError("unknown preflight mode")
    ready = wire.expect(wire.read_frame(peer), "ready", nonce,
                        ("serial", "mode", "volume", "filesystem", "build", "python", "writeCache"))
    volume, cache = ready["volume"], ready["writeCache"]
    fs = "exFAT" if mode == "exfat" else "NTFS"
    if (ready["serial"] != boot["serial"] or ready["mode"] != mode or ready["filesystem"] != fs
            or ready["build"] != WINDOWS_BUILD or ready["python"] != PYTHON_VERSION):
        raise ValueError("guest disk or toolchain does not match the requested preflight")
    if (not isinstance(cache, dict) or set(cache) != {"type", "enabled", "flushSupported"}
            or cache["type"] not in ("write-back", "write-through", "none")
            or type(cache["enabled"]) is not bool or cache["flushSupported"] is not True):
        raise ValueError("guest disk cache or flush policy could not be verified")
    if (mode == "exfat" and volume is not None) or (mode != "exfat" and not valid_hex(volume, 16)):
        raise ValueError("guest reported an invalid native volume")
    arm = {"kind": "arm", "nonce": nonce}
    if mode == "recover":
        if previous is None:
            raise ValueError("missing publication receipt")
        make_scratch(previous["scratch"], volume, path_type=PureWindowsPath)
        if cache != previous["disk"]["writeCache"]:
            raise ValueError("guest NTFS disk cache policy changed across boots")
        arm.update(scratch=previous["scratch"], marker=previous["marker"])
    wire.write_frame(peer, arm)

    result = {"disk": ready}
    if mode == "publish":
        marker = scratch = None
        observations = []
        for phase in ("before-move", "after-move"):
            observed = wire.expect(wire.read_frame(peer), "marker", nonce,
                                   ("lockError", "scratch", "marker"))
            if type(observed["lockError"]) is not int or observed["lockError"] != 33:
                raise ValueError("guest did not prove contention on the witnessed lock")
            make_scratch(observed["scratch"], volume, path_type=PureWindowsPath)
            if scratch is not None and scratch != observed["scratch"]:
                raise ValueError("scratch identity changed between markers")
            scratch = observed["scratch"]
            marker = wire.verify_publish_marker(observed["marker"], volume=volume,
                                                nonce=nonce, previous=marker)
            witness = {"phase": phase, "sha256": wire.frame_digest(observed)}
            observations.append({**witness, "lockError": 33})
            wire.write_frame(peer, {"kind": "ack", "nonce": nonce, **witness})
        wire.expect(wire.read_frame(peer), "published", nonce)
        result.update(marker=marker, scratch=scratch, observations=observations)
    elif mode == "recover":
        observed = wire.expect(wire.read_frame(peer), "recovered", nonce, ("recovery",))
        wire.verify_recovery(observed["recovery"], previous["marker"])
        result.update(recovery=observed["recovery"])
    else:
        wire.expect(wire.read_frame(peer), "refused", nonce)
        result.update(refusal="exFAT")
    return result


def qemu_arguments(root, boot, control, *, data=None, serial=None, installer=None):
    args = [
        "qemu-system-x86_64", "-machine", "q35,smm=on", "-accel", "kvm", "-cpu", "host",
        "-m", "8192", "-smp", "4", "-S", "-nodefaults", "-nic", "none", "-display", "none",
        "-device", "VGA", "-global", "driver=cfi.pflash01,property=secure,value=on",
        "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={OVMF / 'OVMF_CODE_4M.secboot.fd'}",
        "-drive", f"if=pflash,format=raw,unit=1,file={root / 'uefi.fd'}",
        "-chardev", f"socket,id=tpm,path={root / 'tpm.sock'}",
        "-tpmdev", "emulator,id=tpm,chardev=tpm", "-device", "tpm-tis,tpmdev=tpm",
        "-qmp", f"unix:{root / 'qmp.sock'},server=on,wait=off",
        "-chardev", f"socket,id=com1,path={root / 'serial.sock'},server=on,wait=off",
        "-device", "isa-serial,chardev=com1", "-boot", "menu=off",
    ]

    def attach(path, name, device, port, *, direct=False, extra=""):
        backend = {"driver": "file", "filename": str(path), "node-name": name + "-file"}
        if direct:
            backend["cache"] = {"direct": True, "no-flush": False}
        block = {"driver": "raw", "file": name + "-file", "node-name": name}
        if device == "ide-cd":
            backend["read-only"] = block["read-only"] = True
        args.extend(("-blockdev", json.dumps(backend), "-blockdev", json.dumps(block),
                     "-device", f"{device},bus=ide.{port},drive={name},id={name}-device{extra}"))

    attach(boot, "boot", "ide-hd", 0, extra=",bootindex=2")
    if data is not None:
        if not isinstance(serial, str) or re.fullmatch(r"OW[0-9a-f]{16}", serial) is None:
            raise ValueError("invalid virtual SATA disk serial")
        attach(data, "scratch", "ide-hd", 1, direct=True, extra=f",serial={serial},write-cache=on")
    if installer is not None:
        args.append("-no-reboot")
        attach(installer, "installer", "ide-cd", 2, extra=",bootindex=1")
    attach(control, "media", "ide-cd", 3)
    return args


def qmp(peer, command, *, events=None, **arguments):
    request_id = secrets.token_hex(8)
    request = {"execute": command, "id": request_id}
    if arguments:
        request["arguments"] = arguments
    wire.write_frame(peer, request)
    for _ in range(64):
        reply = wire.read_frame(peer)
        if "event" in reply:
            if events is not None:
                events.append(reply)
            continue
        if reply.get("id") != request_id or "return" not in reply or "error" in reply:
            raise ValueError(f"QMP rejected {command}")
        return reply["return"]
    raise ValueError(f"QMP did not answer {command}")


def expect_shutdown(peer, events, reason):
    for _ in range(64):
        frame = events.pop(0) if events else wire.read_frame(peer)
        if frame.get("event") == "SUSPEND_DISK":
            raise ValueError("the guest hibernated instead of shutting down")
        if frame.get("event") == "SHUTDOWN":
            observed = frame.get("data", {})
            if observed.get("guest") is True and observed.get("reason") == reason:
                return
            raise ValueError("QEMU stopped without the requested guest shutdown")
        if "event" not in frame:
            raise ValueError("unexpected QMP message while awaiting shutdown")
    raise ValueError("missing guest shutdown evidence")


def held_file(process, path, *, direct=False):
    expected = path.stat()
    fds = Path(f"/proc/{process.pid}/fd")
    for descriptor in fds.iterdir():
        try:
            actual = descriptor.stat()
            if (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino):
                continue
            meta = (fds.parent / "fdinfo" / descriptor.name).read_text(encoding="ascii")
        except FileNotFoundError:
            continue
        flags = next((int(line.split()[1], 8) for line in meta.splitlines()
                      if line.startswith("flags:")), 0)
        if flags & os.O_RDWR and (not direct or flags & os.O_DIRECT):
            return {"device": expected.st_dev, "inode": expected.st_ino}
    raise ValueError("QEMU does not hold the expected backing file")


def check_block(peer, process, boot_disk, data):
    if not qmp(peer, "query-kvm").get("enabled"):
        raise ValueError("hardware acceleration is unavailable")
    inserted = [item.get("inserted", {}) for item in qmp(peer, "query-block")]
    attached = {node.get("node-name"): node for node in inserted}
    if attached.get("boot", {}).get("file") != str(boot_disk):
        raise ValueError("QEMU did not attach the observed boot file")
    result = {"boot": held_file(process, boot_disk)}
    if data is None:
        if "scratch" in attached:
            raise ValueError("unexpected installer data disk")
        return result

    scratch = attached.get("scratch", {})
    attached_cache = scratch.get("cache", {})
    nodes = qmp(peer, "query-named-block-nodes")
    scratch_file = [node for node in nodes if node.get("node-name") == "scratch-file"]
    if scratch.get("file") != str(data) or len(scratch_file) != 1:
        raise ValueError("QEMU did not attach the observed scratch file")
    file_cache = scratch_file[0].get("cache", {})
    if (scratch_file[0].get("file") != str(data) or attached_cache.get("writeback") is not True
            or attached_cache.get("no-flush") is not False or file_cache.get("direct") is not True
            or file_cache.get("no-flush") is not False):
        raise ValueError("QEMU scratch cache mode differs from the proposal")
    result["scratch"] = {**held_file(process, data, direct=True), "deviceCache": attached_cache,
                         "fileCache": file_cache}
    return result


def remaining(deadline):
    budget = deadline - time.monotonic()
    if budget <= 0:
        raise TimeoutError("orderly preflight time budget expired")
    return budget


@contextmanager
def connect(path, process, deadline, *, read_seconds=None):
    address_deadline = min(deadline, time.monotonic() + 30)
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        while True:
            if process.poll() is not None:
                raise RuntimeError("QEMU exited before its private socket was available")
            sock.settimeout(remaining(address_deadline))
            try:
                sock.connect(str(path))
                break
            except (FileNotFoundError, ConnectionRefusedError):
                time.sleep(0.1)
        budget = remaining(deadline)
        sock.settimeout(budget if read_seconds is None else min(read_seconds, budget))
        with sock.makefile("rwb") as peer:
            yield peer


def start_tpm(root, deadline):
    path = root / "tpm.sock"
    process = subprocess.Popen(
        ["swtpm", "socket", "--tpm2", "--tpmstate", f"dir={root / 'tpm'}",
         "--ctrl", f"type=unixio,path={path}"],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
    )
    ready = min(deadline, time.monotonic() + 5)
    while not path.exists():
        if process.poll() is not None:
            raise RuntimeError("TPM helper exited before its private socket was available")
        remaining(ready)
        time.sleep(0.1)
    return process


def run_boot(root, boot_disk, control, deadline, *, disk=None, boot=None,
             previous=None, installer=None, provisioning=False, expected_boot=None,
             foreign_scratch=None):
    qmp_path = root / "qmp.sock"
    serial_path = root / "serial.sock"
    tpm_path = root / "tpm.sock"
    if any(path.exists() for path in (qmp_path, serial_path, tpm_path)):
        raise ValueError("unexpected socket residue before boot")
    tpm = start_tpm(root, deadline)
    process = subprocess.Popen(
        qemu_arguments(root, boot_disk, control, data=disk,
                       serial=None if boot is None else boot["serial"], installer=installer),
        stdin=subprocess.DEVNULL,
    )
    with connect(qmp_path, process, deadline, read_seconds=(None if installer else 45)) as monitor:
        greeting = wire.read_frame(monitor)
        if "QMP" not in greeting:
            raise ValueError("missing QEMU management greeting")
        qmp(monitor, "qmp_capabilities")
        try:
            attachment = check_block(monitor, process, boot_disk, disk)
            if expected_boot is not None and attachment["boot"] != expected_boot:
                raise ValueError("boot disk changed after provisioning")
            if foreign_scratch is not None and (
                    attachment["scratch"]["device"], attachment["scratch"]["inode"]) == foreign_scratch:
                raise ValueError("preflight scratch disks alias")
            if previous is not None and attachment != previous["hostDisk"]:
                raise ValueError("boot or scratch files changed before recovery")
            events = []
            with connect(serial_path, process, deadline - 45) as peer:
                qmp(monitor, "cont", events=events)
                if installer is not None:
                    # Setup's first requested guest reboot exits this boot-once VM.
                    result = {"hostDisk": attachment}
                elif provisioning:
                    if peer.readline(128) not in (b"ORKWORKS_NTFS_INSTALLED\n",
                                                  b"ORKWORKS_NTFS_INSTALLED\r\n"):
                        raise ValueError("Windows did not finish the approved provisioning sequence")
                    result = {"hostDisk": attachment}
                else:
                    result = exchange(peer, boot, previous)
                    result["hostDisk"] = attachment
                    qmp(monitor, "system_powerdown", events=events)
                stop_reason = "guest-reset" if installer is not None else "guest-shutdown"
                expect_shutdown(monitor, events, stop_reason)
            if process.wait(timeout=min(45, remaining(deadline))) != 0:
                raise ValueError("QEMU did not exit cleanly after the guest orderly shutdown")
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired):
            if process.poll() is None:
                # The only cleanup request is the guest ACPI power button.
                # If it does not work, the isolated runner reclaims the job.
                try:
                    qmp(monitor, "system_powerdown")
                except (OSError, ValueError):
                    pass
            raise
    if tpm.wait(timeout=min(5, remaining(deadline))) != 0:
        raise ValueError("TPM helper did not exit after QEMU closed its control channel")
    for path in (qmp_path, serial_path, tpm_path):
        if path.exists():
            if not stat.S_ISSOCK(path.lstat().st_mode):
                raise ValueError("unexpected entry at a retired QEMU socket")
            path.unlink()
    return result


def digest(path):
    with path.open("rb") as source:
        return file_digest(source, "sha256").hexdigest()


def checked_input(path, checksum):
    if not path.is_file() or path.is_symlink() or digest(path) != checksum:
        raise ValueError("pinned preflight media checksum mismatch")


def iso(folder, output):
    subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-J", "-R",
                    "-V", "ORKWORKS_NTFS", "-o", str(output), str(folder)], check=True)


def redirect_installer_boot(stream):
    """Use Microsoft's adjacent no-prompt EFI image without altering the OS payload."""
    stream.seek(EFI_BOOT_LBA_OFFSET)
    original = int.from_bytes(stream.read(4), "little")
    stream.seek(ISO_SECTOR * EFI_NOPROMPT_LBA)
    no_prompt = stream.read(EFI_BOOT_BYTES)
    if original != EFI_PROMPT_LBA or sha256(no_prompt).hexdigest() != EFI_NOPROMPT_SHA256:
        raise ValueError("pinned Microsoft EFI boot catalog or no-prompt image changed")
    stream.seek(EFI_BOOT_LBA_OFFSET)
    if stream.write(EFI_NOPROMPT_LBA.to_bytes(4, "little")) != 4:
        raise OSError("short EFI boot catalog write")


def make_install_media(root, python_zip):
    payload = root / "install-media"
    payload.mkdir()
    (payload / "OrkWorksNtfsInstall.txt").touch(exist_ok=False)
    for name in FIXTURE:
        shutil.copyfile(SOURCE / name, payload / name)
    with ZipFile(python_zip) as bundle:
        bundle.extractall(payload / "Python")
    embedded = payload / "Python" / "python314._pth"
    embedded.write_text("python314.zip\n.\n..\n", encoding="ascii")
    template = (SOURCE / "ntfs_hosted_setup.xml").read_text(encoding="utf-8")
    credential = "Aa1" + secrets.token_hex(24)
    token = "ORKWORKS_NTFS_FIXTURE_PASSWORD"
    if token not in template:
        raise ValueError("unattended setup template does not contain its credential placeholder")
    answer = payload / "Autounattend.xml"
    answer.write_text(template.replace(token, credential), encoding="utf-8")
    output = root / "install-media.iso"
    try:
        iso(payload, output)
    finally:
        answer.unlink()
    return output


def make_boot_media(root, serial, mode):
    config = {"nonce": secrets.token_hex(16), "serial": serial, "mode": mode, "size": DISK_BYTES}
    payload = root / f"{mode}-media"
    payload.mkdir()
    wire_text = json.dumps(config, ensure_ascii=True, sort_keys=True)
    (payload / "OrkWorksNtfsBoot.json").write_text(wire_text, encoding="ascii")
    output = root / f"{mode}.iso"
    iso(payload, output)
    return output, config


def allocate_disk(path):
    with path.open("xb") as stream:
        os.posix_fallocate(stream.fileno(), 0, DISK_BYTES)
        observed = os.fstat(stream.fileno())
        if observed.st_size != DISK_BYTES or observed.st_blocks * 512 < DISK_BYTES:
            raise ValueError("scratch file was not fully allocated")


def check_runner(env):
    expected = env.get("ORKWORKS_EXPECTED_REVISION")
    image = env.get("ORKWORKS_EXPECTED_IMAGE")
    if (env.get("GITHUB_ACTIONS") != "true" or env.get("GITHUB_EVENT_NAME") != "workflow_dispatch"
            or env.get("GITHUB_REPOSITORY") != "Rambolarsen/orkworks"
            or env.get("GITHUB_ACTOR") != "Rambolarsen"
            or env.get("GITHUB_TRIGGERING_ACTOR") != "Rambolarsen"
            or env.get("GITHUB_RUN_ATTEMPT") != "1"
            or env.get("GITHUB_REF") != "refs/heads/main" or env.get("RUNNER_ARCH") != "X64"
            or not valid_hex(expected, 40) or env.get("GITHUB_SHA") != expected
            or not image or env.get("ImageVersion") != image):
        raise ValueError("the exact hosted preflight dispatch or runner image was not authorized")


def run_preflight(downloads, receipt_path, deadline):
    check_runner(os.environ)
    if not sys.platform.startswith("linux") or platform.machine() != "x86_64":
        raise ValueError("the preflight needs the approved Linux x64 host")
    if not stat.S_ISCHR(Path("/dev/kvm").stat().st_mode) or not os.access("/dev/kvm", os.R_OK | os.W_OK):
        raise ValueError("the approved hosted runner did not expose usable KVM")
    root = Path(tempfile.mkdtemp(prefix="ntfs-preflight-", dir=os.environ["RUNNER_TEMP"])).resolve()
    if shutil.disk_usage(root).free < 28 * (1 << 30):
        raise ValueError("insufficient isolated workspace for Windows and its scratch disks")
    source_iso = downloads / "windows.iso"
    python_zip = downloads / "python.zip"
    checked_input(source_iso, WINDOWS_SHA256)
    checked_input(python_zip, PYTHON_SHA256)
    packages = subprocess.check_output(
        ["dpkg-query", "-W", "-f=${Package}=${Version}\n", "qemu-system-x86", "ovmf", "swtpm", "xorriso"],
        text=True,
    ).splitlines()
    firmware = OVMF / "OVMF_VARS_4M.ms.fd"
    shutil.copyfile(firmware, root / "uefi.fd")
    boot_disk = root / "windows.raw"
    with boot_disk.open("xb") as stream:
        stream.truncate(64 * (1 << 30))
    (root / "tpm").mkdir()
    install = make_install_media(root, python_zip)
    with source_iso.open("r+b") as stream:
        redirect_installer_boot(stream)
    applied = run_boot(root, boot_disk, install, deadline, installer=source_iso)
    installed = run_boot(root, boot_disk, install, deadline, provisioning=True,
                         expected_boot=applied["hostDisk"]["boot"])
    install.unlink()

    ntfs = root / "ntfs.raw"
    allocate_disk(ntfs)
    ntfs_serial = "OW" + secrets.token_hex(8)
    media, boot = make_boot_media(root, ntfs_serial, "publish")
    expected_boot = installed["hostDisk"]["boot"]
    published = run_boot(root, boot_disk, media, deadline, disk=ntfs, boot=boot,
                         expected_boot=expected_boot)
    media, boot = make_boot_media(root, ntfs_serial, "recover")
    recovered = run_boot(root, boot_disk, media, deadline, disk=ntfs, boot=boot,
                         previous=published)

    exfat = root / "exfat.raw"
    allocate_disk(exfat)
    media, boot = make_boot_media(root, "OW" + secrets.token_hex(8), "exfat")
    used = published["hostDisk"]["scratch"]
    refused = run_boot(root, boot_disk, media, deadline, disk=exfat, boot=boot,
                       expected_boot=expected_boot, foreign_scratch=(used["device"], used["inode"]))
    fs = subprocess.check_output(["stat", "--file-system", "--format=%T", str(root)],
                                 text=True).strip()
    receipt = {"source": os.environ["GITHUB_SHA"], "runnerImage": os.environ["ImageVersion"],
               "packages": packages, "hostFilesystem": fs, "windowsIso": WINDOWS_SHA256,
               "installerEfiNoPrompt": EFI_NOPROMPT_SHA256,
               "pythonArchive": PYTHON_SHA256, "firmware": {
                   "code": digest(OVMF / "OVMF_CODE_4M.secboot.fd"),
                   "variablesSeed": digest(firmware),
               },
               "sourceDigests": {name: digest(SOURCE / name) for name in FIXTURE},
               "publication": published, "recovery": recovered, "unsupported": refused,
               "abruptCuts": 0}
    with receipt_path.open("xb") as stream:
        wire.write_frame(stream, receipt)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: ntfs_hosted_preflight.py VERIFIED_DOWNLOAD_DIR RECEIPT_PATH")
    run_preflight(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve(),
                  time.monotonic() + 42 * 60)
