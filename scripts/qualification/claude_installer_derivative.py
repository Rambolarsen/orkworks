"""Offline, catalog-only derivative of the pinned Server evaluation ISO.

No media acquisition, executable invocation or boot is performed here. The
fixture-only seam accepts synthetic pins; the public entry point is fixed.
"""
from dataclasses import dataclass
from hashlib import sha256
from importlib.metadata import version
import os
from pathlib import Path
import re
import shutil
import stat
import struct


_SECTOR = 2048
_EFI_SIZE = 1474560
_CHUNK = 1024 * 1024
_PROMPT = "/efi/microsoft/boot/efisys.bin"
_NOPROMPT = "/efi/microsoft/boot/efisys_noprompt.bin"
_RESERVE = 9 * 1024**3


@dataclass(frozen=True)
class MediaPin:
    size: int
    sha256: str
    prompt_sha256: str
    noprompt_sha256: str


_SOURCE = MediaPin(
    5044094976,
    "3e4fa6d8507b554856fc9ca6079cc402df11a8b79344871669f0251535255325",
    "3c9eda1afa10b8c6d9bb061a3a1fa16e4c633a2d1d2382dc9a6e5d248d66b61f",
    "e7eb523c4468ffd2853723b1646ac41f655716b0906b1d665d35b315bf223e96",
)


@dataclass(frozen=True)
class _Layout:
    field: int
    old_rba: int
    replacement_rba: int
    catalog: bytes
    members: tuple


def _read_exact(stream, offset, length, size):
    if offset < 0 or length < 0 or offset + length > size:
        raise ValueError("ISO extent out of bounds")
    stream.seek(offset)
    data = stream.read(length)
    if len(data) != length:
        raise ValueError("truncated ISO extent")
    return data


def _digest(stream):
    stream.seek(0)
    result = sha256()
    while chunk := stream.read(_CHUNK):
        result.update(chunk)
    return result.hexdigest()


def _file_extent(iso, path, size):
    extents = iso.get_file_byte_extents(udf_path=path)
    if len(extents) != 1:
        raise ValueError("EFI image is not one contiguous extent")
    offset, length = extents[0]
    if offset % _SECTOR or length != _EFI_SIZE or offset + length > size:
        raise ValueError("unexpected EFI image extent")
    return offset


def _geometry(image):
    if (len(image) != _EFI_SIZE or image[510:512] != b"\x55\xaa"
            or struct.unpack_from("<H", image, 11)[0] != 512
            or struct.unpack_from("<H", image, 19)[0] != 2880):
        raise ValueError("unexpected EFI FAT image geometry")
    return image[11:36]


def _member_extents(iso, catalog, field, size):
    views = ["iso_path", "udf_path"]
    if iso.has_joliet():
        views.append("joliet_path")
    if iso.has_rock_ridge():
        views.append("rr_path")
    members = []
    for view in views:
        for directory, _dirs, files in iso.walk(**{view: "/"}):
            for name in files:
                path = directory.rstrip("/") + "/" + name
                record = iso.get_record(**{view: path})
                extents = tuple(iso.get_file_byte_extents(**{view: path}))
                if any(off < 0 or n < 0 or off + n > size for off, n in extents):
                    raise ValueError("named member out of bounds")
                overlaps = any(off < field + 4 and field < off + n for off, n in extents)
                if overlaps and not any(record is item for item in catalog.dirrecords):
                    raise ValueError("catalog field overlaps another named member")
                members.append((view, path, extents))
                if len(members) > 100000:
                    raise ValueError("unbounded ISO member inventory")
    return tuple(sorted(members))


def _inspect(stream, pin, *, derivative=False):
    if version("pycdlib") != "1.22.0":
        raise ValueError("unexpected ISO parser version")
    from pycdlib import PyCdlib, pycdlibexception

    iso = PyCdlib()
    try:
        stream.seek(0)
        iso.open_fp(stream)
        catalog = iso.eltorito_boot_catalog
        if not iso.has_udf() or iso.logical_block_size != _SECTOR or catalog is None:
            raise ValueError("unexpected ISO/UDF boot catalog")
        entries = [entry for section in catalog.sections if section.platform_id == 0xef
                   for entry in section.section_entries]
        if (len(entries) != 1 or catalog.validation_entry.platform_id == 0xef
                or catalog.record_length() + 32 > _SECTOR):
            raise ValueError("ambiguous EFI boot catalog")
        entry = entries[0]
        if (entry.boot_indicator != 0x88 or entry.boot_media_type != 0
                or not 0 < entry.sector_count <= 2880):
            raise ValueError("unexpected EFI entry geometry")
        prompt_offset = _file_extent(iso, _PROMPT, pin.size)
        replacement_offset = _file_extent(iso, _NOPROMPT, pin.size)
        prompt = _read_exact(stream, prompt_offset, _EFI_SIZE, pin.size)
        replacement = _read_exact(stream, replacement_offset, _EFI_SIZE, pin.size)
        if (sha256(prompt).hexdigest() != pin.prompt_sha256
                or sha256(replacement).hexdigest() != pin.noprompt_sha256
                or _geometry(prompt) != _geometry(replacement)):
            raise ValueError("EFI source image pin or geometry mismatch")
        current = _read_exact(stream, entry.load_rba * _SECTOR, _EFI_SIZE, pin.size)
        target_rba = replacement_offset // _SECTOR
        if derivative:
            if entry.load_rba != target_rba or current != replacement:
                raise ValueError("derivative does not resolve pinned EFI target")
        elif current != prompt or entry.load_rba == target_rba:
            raise ValueError("source EFI target mismatch")
        catalog_offset = catalog.extent_location() * _SECTOR
        raw_catalog = _read_exact(stream, catalog_offset, _SECTOR, pin.size)
        matching = [i for i in range(0, catalog.record_length(), 32)
                    if raw_catalog[i:i+32] == entry.record()]
        if len(matching) != 1:
            raise ValueError("ambiguous raw EFI catalog entry")
        field = catalog_offset + matching[0] + 8
        members = _member_extents(iso, catalog, field, pin.size)
        return _Layout(field, entry.load_rba, target_rba, raw_catalog, members)
    except (pycdlibexception.PyCdlibException, AttributeError, TypeError, IndexError, struct.error) as error:
        raise ValueError("invalid ISO layout") from error
    finally:
        if getattr(iso, "_initialized", False):
            iso.close()


def _copy_source(source, output):
    source.seek(0)
    shutil.copyfileobj(source, output, _CHUNK)


def _verify_copy(source, output, pin, layout):
    source.seek(0)
    output.seek(0)
    source_hash, output_hash = sha256(), sha256()
    old = struct.pack("<I", layout.old_rba)
    new = struct.pack("<I", layout.replacement_rba)
    offset = 0
    while original := source.read(_CHUNK):
        actual = output.read(len(original))
        expected = bytearray(original)
        start, end = max(offset, layout.field), min(offset + len(original), layout.field + 4)
        if start < end:
            if original[start-offset:end-offset] != old[start-layout.field:end-layout.field]:
                raise ValueError("source catalog changed")
            expected[start-offset:end-offset] = new[start-layout.field:end-layout.field]
        if actual != expected:
            raise ValueError("derivative changed outside the verified catalog field")
        source_hash.update(original)
        output_hash.update(actual)
        offset += len(original)
    if offset != pin.size or output.read(1) or source_hash.hexdigest() != pin.sha256:
        raise ValueError("source or derivative size/digest drift")
    return output_hash.hexdigest()


def _private_file(info, mode):
    return (stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid()
            and info.st_nlink == 1 and stat.S_IMODE(info.st_mode) == mode)


def _same_path(path, info):
    try:
        current = path.lstat()
    except FileNotFoundError:
        return False
    return (stat.S_ISREG(current.st_mode)
            and (current.st_dev, current.st_ino) == (info.st_dev, info.st_ino))


def _derive(source, destination, pin, *, reserve_bytes):
    source, destination = Path(source), Path(destination)
    if (not source.is_absolute() or not destination.is_absolute()
            or source.parent != destination.parent or source == destination
            or source.parent.resolve(strict=True) != source.parent
            or source.parent.stat().st_uid != os.geteuid()
            or stat.S_IMODE(source.parent.stat().st_mode) & 0o077):
        raise ValueError("source and derivative must be distinct files in private scratch")
    if destination.exists() or destination.is_symlink():
        raise FileExistsError(destination)
    if type(reserve_bytes) is not int or reserve_bytes < 0:
        raise ValueError("invalid capacity reserve")
    if type(pin.size) is not int or pin.size <= 0 or any(
            not isinstance(value, str) or not re.fullmatch("[0-9a-f]{64}", value)
            for value in (pin.sha256, pin.prompt_sha256, pin.noprompt_sha256)):
        raise ValueError("invalid source pin")
    with os.fdopen(os.open(source, os.O_RDONLY | os.O_NOFOLLOW), "rb") as original:
        info = os.fstat(original.fileno())
        if (not _private_file(info, 0o400) or info.st_size != pin.size
                or _digest(original) != pin.sha256):
            raise ValueError("source size, digest or read-only identity mismatch")
        if shutil.disk_usage(source.parent).free < pin.size + reserve_bytes:
            raise ValueError("insufficient private derivative capacity")
        layout = _inspect(original, pin)
        created = None
        try:
            fd = os.open(destination, os.O_RDWR | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
            with os.fdopen(fd, "w+b") as output:
                created = os.fstat(output.fileno())
                _copy_source(original, output)
                if output.tell() != pin.size:
                    raise ValueError("truncated derivative copy")
                output.seek(layout.field)
                output.write(struct.pack("<I", layout.replacement_rba))
                output.flush()
                digest = _verify_copy(original, output, pin, layout)
                reopened = _inspect(output, pin, derivative=True)
                expected_catalog = bytearray(layout.catalog)
                relative = layout.field % _SECTOR
                struct.pack_into("<I", expected_catalog, relative, layout.replacement_rba)
                if (reopened.field != layout.field or reopened.members != layout.members
                        or reopened.catalog != expected_catalog):
                    raise ValueError("reopened ISO member or catalog drift")
                if (not _same_path(source, info) or not _same_path(destination, created)
                        or not _private_file(os.fstat(original.fileno()), 0o400)
                        or not _private_file(os.fstat(output.fileno()), 0o600)):
                    raise ValueError("source or derivative custody changed")
                os.fchmod(output.fileno(), 0o400)
                os.fsync(output.fileno())
            return {"sourceSha256": pin.sha256, "derivativeSha256": digest,
                    "catalogFieldOffset": layout.field, "size": pin.size}
        except BaseException:
            if created is not None and _same_path(destination, created):
                destination.unlink()
            raise


def create_installer_derivative(source, destination):
    """Derive only the exact approved source into a new private read-only file."""
    return _derive(source, destination, _SOURCE, reserve_bytes=_RESERVE)
