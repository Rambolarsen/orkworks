"""Assemble fixed, offline Linux initramfs inputs without mounting or booting."""

import argparse
import gzip
import hashlib
import io
import json
import stat
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
PREFIX = "ubuntu-24.04-server-cloudimg-"
PYTHON = "usr/lib/python3.12/"
LOADERS = {"arm64": "lib/ld-linux-aarch64.so.1", "amd64": "lib64/ld-linux-x86-64.so.2"}
CANDIDATE = "1c3eafab9aa411fd3674bb233f9447d5e0d8b808c79c2b22fe7d721729c30f46"


@contextmanager
def verified(source, digest):
    # Parse the exact checked bytes, even if the input path is later replaced.
    with source.open("rb") as handle:
        data = handle.read(650 * 1024 * 1024 + 1)
    if hashlib.sha256(data).hexdigest() != digest:
        raise ValueError(f"unexpected digest for {source.name}")
    with io.BytesIO(data) as snapshot:
        yield snapshot


def archive(files):
    """Deterministic Linux newc archive, no links or inherited host metadata."""
    entries = {}
    for name, data in files.items():
        parts = name.split("/")
        if any(p in ("", ".", "..") or "\0" in p for p in parts) or name == "TRAILER!!!":
            raise ValueError("invalid guest path")
        for end in range(1, len(parts)):
            entries["/".join(parts[:end])] = (stat.S_IFDIR | 0o755, b"")
        executable = name == "init" or name in LOADERS.values() or name.startswith("usr/bin/")
        mode = 0o555 if executable else 0o444
        entries[name] = (stat.S_IFREG | mode, data)
    out = bytearray()
    ordered = sorted(entries.items()) + [("TRAILER!!!", (0, b""))]
    for ino, (name, (mode, data)) in enumerate(ordered, 1):
        label = name.encode("ascii") + b"\0"
        fields = (ino, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(label), 0)
        out.extend(("070701" + "".join(f"{n:08x}" for n in fields)).encode("ascii"))
        for part in (label, data):
            out.extend(part)
            out.extend(bytes(-len(out) % 4))
    return bytes(out)


def guest_files(disk, arch):
    from dissect.extfs import ExtFS
    from dissect.hypervisor.disk.qcow2 import QCow2
    from dissect.volume.disk import Disk
    import zstandard

    partitions = Disk(QCow2(disk).open()).partitions
    fs = ExtFS(next(p for p in partitions if p.number == 1).open())

    def read(path):
        node = fs.get(path)
        if node.filetype != stat.S_IFREG:
            raise ValueError(f"expected regular guest file: {path}")
        return node.open().read()

    arm = arch == "arm64"
    triplet = ("aarch64" if arm else "x86_64") + "-linux-gnu"
    lib = "usr/lib/" + triplet + "/"
    loader = LOADERS[arch]
    files = {loader: read(lib + loader.split("/")[-1])}
    for name in ("libc.so.6", "libm.so.6", "libcrypto.so.3", "libexpat.so.1",
                 "libz.so.1", "libzstd.so.1", "liblzma.so.5"):
        node = fs.get(lib + name)
        target = node.link if node.filetype == stat.S_IFLNK else name
        if "/" in target:
            raise ValueError("unexpected library target")
        files[lib + name] = read(lib + target)
    for binary in ("usr/bin/python3.12", "usr/bin/kmod"):
        files[binary] = read(binary)
    for package in ("encodings", "collections", "re"):
        folder = PYTHON + package + "/"
        for entry in fs.get(folder).iterdir():
            if entry.filename.endswith(".py"):
                files[folder + entry.filename] = read(folder + entry.filename)
    for module in ("os", "abc", "codecs", "socket", "selectors", "enum", "types",
                   "operator", "functools", "reprlib", "keyword", "copyreg",
                   "warnings", "struct", "_collections_abc", "_weakrefset", "io"):
        name = PYTHON + module + ".py"
        files[name] = read(name)

    drivers = ["net/vmw_vsock/vsock"]
    if arm:
        drivers += ["net/vmw_vsock/vmw_vsock_virtio_transport_common",
                    "net/vmw_vsock/vmw_vsock_virtio_transport"]
    else:
        drivers += ["drivers/hv/hv_vmbus", "net/vmw_vsock/hv_sock"]
    for index, driver in enumerate(drivers):
        raw = read(f"usr/lib/modules/6.8.0-155-generic/kernel/{driver}.ko.zst")
        files[f"drivers/{index}.ko"] = zstandard.ZstdDecompressor().decompress(raw, 16 << 20)

    with verified(HERE / "add.py", CANDIDATE) as case:
        files[PYTHON + "guest/add.py"] = case.read()
    files[PYTHON + "guest/__init__.py"] = b""
    files[PYTHON + "guest/endpoint.py"] = (HERE / "endpoint.py").read_bytes()
    files["init"] = b"#!/usr/bin/python3.12 -ISB\nfrom guest.endpoint import main\nmain()\n"
    return files


def check_runtime(files, arch):
    """Check guest ABI, dynamic loader and libraries without executing any ELF."""
    from elftools.elf.elffile import ELFFile

    machine = "EM_AARCH64" if arch == "arm64" else "EM_X86_64"
    for path, data in files.items():
        if not data.startswith(b"\x7fELF"):
            continue
        elf = ELFFile(io.BytesIO(data))
        if elf.header.e_machine != machine:
            raise ValueError(f"unexpected architecture in {path}")
        for segment in elf.iter_segments():
            if segment.header.p_type == "PT_INTERP":
                if segment.get_interp_name() != "/" + LOADERS[arch] or LOADERS[arch] not in files:
                    raise ValueError(f"missing ELF loader for {path}")
        dynamic = elf.get_section_by_name(".dynamic")
        if dynamic is not None:
            for tag in dynamic.iter_tags("DT_NEEDED"):
                if not any(name.endswith("/" + tag.needed) for name in files):
                    raise ValueError(f"missing library {tag.needed} for {path}")


def build(inputs, output, arch):
    pins = (HERE.parent / "inputs/SHA256SUMS").read_text().splitlines()
    pins = {path: digest for digest, path in map(str.split, pins)}
    base = PREFIX + arch
    for name in (base + ".manifest", "unpacked/" + base + "-initrd-generic"):
        with verified(inputs / name, pins[name]):
            pass
    name = "unpacked/" + base + "-vmlinuz-generic"
    with verified(inputs / name, pins[name]) as src:
        kernel = gzip.decompress(src.read()) if arch == "arm64" else src.read()
    name = base + ".img"
    with verified(inputs / name, pins[name]) as disk:
        files = guest_files(disk, arch)
    check_runtime(files, arch)
    payload = archive(files)
    output.mkdir(mode=0o700)
    for name, data in (("kernel", kernel), ("initramfs.cpio", payload)):
        (output / name).write_bytes(data)
    report = {name: hashlib.sha256(data).hexdigest()
              for name, data in (("kernel", kernel), ("initramfs.cpio", payload))}
    report.update(arch=arch, file_count=len(files), status="unbooted")
    (output / "inventory.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("arch", choices=["arm64", "amd64"])
    parser.add_argument("inputs", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    build(args.inputs, args.output, args.arch)
