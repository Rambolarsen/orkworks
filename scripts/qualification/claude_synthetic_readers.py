"""Measure candidate readers on private generated fixtures, never actual media.

This is a test program, not a disk/firmware collector. It accepts no paths,
uses only non-bootable fixtures generated here, and prints synthetic receipts.
"""
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
from struct import pack, pack_into, unpack
import subprocess
import sys
import tempfile
from uuid import UUID


MIB = 1024**2
SECTOR = 512
PARTITIONS = ((2048, 133119), (133120, 165887), (165888, 296959))
DUMMY_A = "e9cab800-506a-4e30-bab1-2365e2738693"
DUMMY_B = "2a916090-4e44-44b9-a6c9-57d9121db981"
_READER_PACKAGES = {**dict.fromkeys(("mmls", "fls", "ifind", "istat", "icat"), "sleuthkit"),
                    "virt-fw-vars": "python3-virt-firmware"}
_tools = {}


def synthetic_records():
    # No boot variable, enrolled key, certificate, guest bytes or real namespace.
    return (("OrkSyntheticA", DUMMY_A, 0x27, b"harmless fixture bytes"),
            ("OrkSyntheticB", DUMMY_B, 7, b"\x00\x01\xfffake"))


def firmware_fixture(records):
    """Build a 64 KiB artificial EDK II data-only FV with opaque fake records."""
    size = 65536
    volume = bytearray(pack("<16s16sQ4sIHHHBBIIII", bytes(16),
                            UUID("fff12b8d-7696-4c8b-a985-2747075b4f50").bytes_le,
                            size, b"_FVH", 0x0004feff, 72, 0, 0, 0, 2,
                            1, size, 0, 0))
    pack_into("<H", volume, 50, -sum(unpack("<36H", volume)) & 0xffff)
    volume.extend(UUID("aaf32c78-947b-439a-a180-2e144ec37792").bytes_le)
    volume.extend(pack("<IBBHI", size-72, 0x5a, 0xfe, 0, 0))
    timestamp = pack("<HBBBBBBIhBB", 2026, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0)
    for name, guid, attr, data in records:
        # Synthetic namespace and names only; never accept arbitrary policy records.
        if guid not in (DUMMY_A, DUMMY_B) or name not in ("OrkSyntheticA", "OrkSyntheticB"):
            raise ValueError("not a synthetic variable fixture")
        encoded = name.encode("utf-16-le") + b"\0\0"
        volume.extend(pack("<HBBIQ16sIII16s", 0x55aa, 0x3f, 0, attr, 0, timestamp, 0,
                           len(encoded), len(data), UUID(guid).bytes_le))
        volume.extend(encoded + data)
        volume.extend(b"\xff" * (-len(volume) % 4))
    if len(volume) > size:
        raise ValueError("oversized synthetic variable fixture")
    return bytes(volume) + b"\xff" * (size-len(volume))


def _unique_pairs(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("duplicate JSON field")
        result[key] = value
    return result


def read_export(data):
    """Decode the candidate *synthetic* JSON output shape, not a firmware image."""
    if len(data) > 65536:
        raise ValueError("oversized synthetic export")
    obj = json.loads(data, object_pairs_hook=_unique_pairs)
    if type(obj) is not dict or type(obj.get("version")) is not int or obj["version"] != 2 or type(obj.get("variables")) is not list:
        raise ValueError("unexpected synthetic export grammar")
    result = {}
    for row in obj["variables"]:
        if (type(row) is not dict or type(row.get("name")) is not str or type(row.get("guid")) is not str
                or type(row.get("attr")) is not int or type(row.get("data")) is not str
                or not re.fullmatch("(?:[0-9a-f]{2})+", row["data"])):
            raise ValueError("invalid synthetic export record")
        key = (row["name"], row["guid"])
        if key in result or key[1] not in (DUMMY_A, DUMMY_B) or key[0] not in ("OrkSyntheticA", "OrkSyntheticB"):
            raise ValueError("unexpected or duplicate synthetic identity")
        result[key] = (*key, row["attr"], bytes.fromhex(row["data"]))
    return tuple(result[key] for key in sorted(result))


def partition_rows(text):
    if "GUID Partition Table (EFI)" not in text or "Units are in 512-byte sectors" not in text:
        raise ValueError("unexpected synthetic partition output")
    result = []
    for line in text.splitlines():
        match = re.fullmatch(r"[0-9]+:\s+[0-9]+\s+([0-9]+)\s+([0-9]+)\s+([0-9]+)\s+.+", line)
        if match:
            start, end, count = map(int, match.groups())
            if count != end-start+1:
                raise ValueError("inconsistent synthetic partition row")
            result.append((start, end))
    return tuple(result)


def select_file(text, name):
    matches = []
    for line in text.splitlines():
        match = re.fullmatch(r"r/r ([0-9]+(?:-[0-9]+-[0-9]+)?):\t(.+)", line)
        if match and match[2] == name:
            matches.append(match[1])
    if len(matches) != 1:
        raise ValueError("missing or ambiguous synthetic file")
    return matches[0]


def match_lookup(text, inode):
    address = text.strip()
    if address not in (inode, inode.split("-")[0]):
        raise ValueError("synthetic file lookup disagrees with listing")
    return address


def check_metadata(text, fstype, inode, name, size):
    """Check only the exact resident toy-file metadata shape observed in CI."""
    lines = text.splitlines()
    if fstype == "fat":
        required = (f"Directory Entry: {inode}", "Allocated", "File Attributes: File, Archive",
                    f"Size: {size}", f"Name: {name}")
    elif fstype == "ntfs":
        base, attr, index = inode.split("-")
        data_lines = [line for line in lines if line.startswith("Type: $DATA ")]
        pattern = rf"Type: \$DATA \({attr}-{index}\)\s+Name: N/A\s+Resident\s+size: {size}"
        if (len(data_lines) != 1 or not re.fullmatch(pattern, data_lines[0])
                or not any(re.fullmatch(rf"Entry: {base}\s+Sequence: [0-9]+", line) for line in lines)):
            raise ValueError("unexpected synthetic NTFS unnamed data record")
        required = ("Allocated File", "Links: 1", f"Name: {name}")
    else:
        raise ValueError("not a synthetic filesystem kind")
    if not all(lines.count(line) == 1 for line in required):
        raise ValueError("unexpected synthetic allocated-file metadata")


def check_missing(status, stdout, stderr):
    # A success exit alone does not prove a name was found by this version.
    if (status, stdout, stderr) != (0, b"File not found\n", b""):
        raise ValueError("synthetic missing-name observation drifted")


def _run(*argv, expected=True):
    # All commands below are fixed tools and generated fixture paths. A live
    # collector would require streaming bounds and retained-process custody.
    executable = _tools.get(argv[0], argv[0])
    result = subprocess.run((str(executable), *argv[1:]), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            timeout=30, check=False,
                            env={**os.environ, "LC_ALL": "C", "TZ": "UTC"})
    if len(result.stdout)+len(result.stderr) > 65536:
        raise ValueError("oversized synthetic command output")
    if expected and result.returncode != 0:
        raise RuntimeError(f"{argv[0]} failed ({result.returncode}): {result.stderr.decode(errors='replace')}")
    return result


def _digest(path):
    with path.open("rb") as file:
        digest = sha256()
        while chunk := file.read(MIB):
            digest.update(chunk)
        return digest.hexdigest()


def _snapshot(path):
    st = path.stat()
    return st.st_dev, st.st_ino, st.st_size, st.st_mode, _digest(path)


def _empty(path, size):
    with path.open("xb") as file:
        file.truncate(size)


def invocation_path(path):
    # Preserve the multicall symlink name (for example mmd -> mtools) in argv[0].
    path = Path(path).absolute()
    if not path.is_file():
        raise ValueError(f"candidate executable unavailable: {path}")
    return path


def _measure_tools():
    # Package and .deb identities are recorded by the CI install step.
    files = set()
    for name in ("mmls", "fls", "ifind", "istat", "icat", "virt-fw-vars", "python3", "sgdisk",
                 "mkfs.fat", "mmd", "mcopy", "mkntfs", "ntfscp"):
        if name in _READER_PACKAGES:
            nominal = Path("/usr/bin") / name
            owner = _run("/usr/bin/dpkg-query", "-S", str(nominal)).stdout.decode("ascii").strip()
            if owner != f"{_READER_PACKAGES[name]}: {nominal}":
                raise ValueError(f"candidate executable is not owned by pinned package: {name}")
            path = invocation_path(nominal)
        else:
            path = invocation_path(sys.executable if name == "python3" else (shutil.which(name) or ""))
        _tools[name] = path
        print(f"tool {name} {path} -> {path.resolve(strict=True)} {_digest(path)}", flush=True)
        if name in ("mmls", "fls", "ifind", "istat", "icat"):
            libs = _run("/usr/bin/ldd", str(path)).stdout.decode("ascii")
            for line in libs.splitlines():
                match = re.search(r"(?:=>\s+)?(/[^\s]+)\s+\(", line)
                if match:
                    files.add(Path(match[1]).resolve(strict=True))
                elif "not found" in line:
                    raise ValueError("reader library unavailable")
    files.update(Path(line) for line in _run("/usr/bin/dpkg", "-L", "python3-virt-firmware").stdout.decode().splitlines()
                 if line.endswith(".py") and Path(line).is_file())
    for path in sorted(files):
        print(f"dependency {path} {_digest(path)}", flush=True)


def _disk_fixture(root):
    disk = root / "synthetic.raw"
    fat, ntfs, payload = root / "fat.raw", root / "ntfs.raw", root / "payload"
    _empty(disk, 146*MIB)
    _empty(fat, 64*MIB)
    _empty(ntfs, 64*MIB)
    fake = b"OrkWorks synthetic only\r\n"
    payload.write_bytes(fake)
    _run("sgdisk", "--clear", "--new=1:2048:133119", "--typecode=1:ef00",
         "--change-name=1:FAKE-EFI", "--new=2:133120:165887", "--typecode=2:0c01",
         "--change-name=2:FAKE-MSR", "--new=3:165888:296959", "--typecode=3:0700",
         "--change-name=3:FAKE-NTFS", str(disk))
    _run("mkfs.fat", "-F", "32", "-n", "SYNTHFAT", str(fat))
    _run("mmd", "-i", str(fat), "::/FIXTURE")
    _run("mcopy", "-i", str(fat), str(payload), "::/FIXTURE/PROOF.TXT")
    _run("mkntfs", "-F", "-Q", "-L", "SYNTHNTFS", str(ntfs))
    _run("ntfscp", str(ntfs), str(payload), "/State.ini")
    with disk.open("r+b") as dest:
        for source, (start, _) in zip((fat, ntfs), (PARTITIONS[0], PARTITIONS[2])):
            dest.seek(start*SECTOR)
            with source.open("rb") as src:
                shutil.copyfileobj(src, dest, MIB)
    disk.chmod(0o400)
    before = _snapshot(disk)
    layout = _run("mmls", "-t", "gpt", "-i", "raw", "-b", "512", str(disk)).stdout.decode("ascii")
    print("synthetic mmls:\n"+layout, flush=True)
    if partition_rows(layout) != PARTITIONS:
        raise ValueError("synthetic GPT geometry mismatch")
    for fstype, offset, name in (("fat", PARTITIONS[0][0], "FIXTURE/PROOF.TXT"),
                                 ("ntfs", PARTITIONS[2][0], "State.ini")):
        options = ("-f", fstype, "-i", "raw", "-b", "512", "-o", str(offset))
        # Recursive listing is restricted to this generated toy filesystem.
        listing = _run("fls", "-r", "-p", "-u", *options, str(disk)).stdout.decode("ascii")
        inode = select_file(listing, name)
        found = match_lookup(_run("ifind", "-n", "/"+name, *options, str(disk)).stdout.decode("ascii"), inode)
        metadata = _run("istat", *options, str(disk), inode.split("-")[0]).stdout.decode("ascii")
        check_metadata(metadata, fstype, inode, name.rsplit("/", 1)[-1], len(fake))
        recovered = _run("icat", *options, str(disk), inode).stdout
        if recovered != fake:
            raise ValueError("synthetic file extraction byte mismatch")
        print(f"synthetic {fstype} {name} inode={inode} ifind={found} sha256={sha256(recovered).hexdigest()}", flush=True)
        print(f"synthetic {fstype} istat:\n{metadata}", flush=True)
        missing = _run("ifind", "-n", "/OrkNeverPresent", *options, str(disk), expected=False)
        print(f"synthetic {fstype} missing-file exit={missing.returncode} stdout={missing.stdout!r} stderr={missing.stderr!r}", flush=True)
        check_missing(missing.returncode, missing.stdout, missing.stderr)
    if _snapshot(disk) != before:
        raise ValueError("synthetic disk changed during read")
    print(f"synthetic disk unchanged sha256={before[-1]}", flush=True)


def _variable_fixture(root):
    path = root / "synthetic-vars.raw"
    path.write_bytes(firmware_fixture(synthetic_records()))
    path.chmod(0o400)
    before = _snapshot(path)
    export = root / "synthetic-vars.json"
    _run("virt-fw-vars", "--input", str(path), "--output-json", str(export))
    if not export.is_file() or export.stat().st_size > 65536:
        raise ValueError("missing or oversized synthetic export file")
    result = export.read_bytes()
    observed = read_export(result)
    if observed != synthetic_records():
        raise ValueError("synthetic variable value/identity mismatch")
    if _snapshot(path) != before:
        raise ValueError("synthetic variable image changed during read")
    print("synthetic variable export:\n"+result.decode("ascii"), flush=True)
    print(f"synthetic variables unchanged sha256={before[-1]}", flush=True)
    # The export may collapse active same-name records from distinct fake GUIDs.
    # Observe this limitation rather than treating normalized JSON as raw proof.
    collision = root / "synthetic-name-collision.raw"
    a, b = synthetic_records()
    collision.write_bytes(firmware_fixture((a, (a[0], b[1], b[2], b[3]))))
    collision.chmod(0o400)
    before = _snapshot(collision)
    export = root / "synthetic-collision.json"
    result = _run("virt-fw-vars", "--input", str(collision), "--output-json", str(export), expected=False)
    classification = "unavailable"
    if result.returncode == 0 and export.is_file() and export.stat().st_size <= 65536:
        try:
            observed = read_export(export.read_bytes())
            expected = tuple(sorted((a, (a[0], b[1], b[2], b[3]))))
            classification = "preserved" if observed == expected else "identity-loss-or-drift"
            print(f"synthetic collision expected names={[(r[0], r[1]) for r in expected]!r} "
                  f"observed names={[(r[0], r[1]) for r in observed]!r}", flush=True)
        except ValueError:
            classification = "ambiguous-or-invalid-export"
    print(f"synthetic distinct-namespace same-name export {classification} exit={result.returncode} stdout={result.stdout!r} stderr={result.stderr!r}", flush=True)
    if _snapshot(collision) != before:
        raise ValueError("synthetic collision image changed during read")
    if classification != "identity-loss-or-drift":
        raise ValueError("candidate synthetic collision behavior changed; review required")


def main():
    if len(sys.argv) != 1 or sys.platform != "linux" or os.geteuid() == 0:
        raise SystemExit("synthetic Linux non-root fixture only; no input paths")
    with tempfile.TemporaryDirectory(prefix="orkworks-synthetic-readers-") as scratch:
        root = Path(scratch)
        previous = Path.cwd()
        os.chdir(root)
        try:
            _measure_tools()
            _disk_fixture(root)
            _variable_fixture(root)
        finally:
            os.chdir(previous)
    print("synthetic-only reader observation complete; no guest, real firmware or installed image", flush=True)


if __name__ == "__main__":
    main()
