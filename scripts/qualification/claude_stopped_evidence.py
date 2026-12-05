"""Review-only normalization of extracted records, exercised on fake bytes.

No disk, firmware, filesystem, process or guest access. Before live use a
separately qualified collector must prove GPT integrity, file identity and
read-only bounded extraction from the stopped retained media.
"""
from dataclasses import dataclass
from hashlib import sha256

from claude_provisioning import StoppedEvidence, _check_inputs


_PARTITION_TYPES = ("c12a7328-f81f-11d2-ba4b-00a0c93ec93b",  # ESP
                    "e3c9e316-0b5c-4db8-817d-f92df00215ae",  # MSR
                    "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7")  # Windows basic data
_KEY_NAMES = (("8be4df61-93ca-11d2-aa0d-00e098032b8c", "PK"),
              ("8be4df61-93ca-11d2-aa0d-00e098032b8c", "KEK"),
              ("d719b2cb-3d3a-4596-a3bc-dad00e67656f", "db"),
              ("d719b2cb-3d3a-4596-a3bc-dad00e67656f", "dbx"))
_STATES = ("IMAGE_STATE_GENERALIZE_RESEAL_TO_OOBE", "IMAGE_STATE_SPECIALIZE_RESEAL_TO_OOBE",
           "IMAGE_STATE_COMPLETE")
_MIB = 1024**2


@dataclass(frozen=True)
class Partition:
    type_guid: str
    first_lba: int
    last_lba: int


@dataclass(frozen=True)
class File:
    partition_lba: int
    path: str
    data: bytes


@dataclass(frozen=True)
class Variable:
    guid: str
    name: str
    attributes: int
    data: bytes


def _bounded_bytes(data, limit):
    if type(data) is not bytes or not 0 < len(data) <= limit:
        raise ValueError("missing or oversized extracted data")
    return data


def _state(data):
    # Narrow candidate grammar; real source encoding/content still needs qualification.
    try:
        text = data.decode("utf-16-le" if data.startswith(b"\xff\xfe") else "ascii")
    except UnicodeError as error:
        raise ValueError("unrecognized image state encoding") from error
    # Permit LF or CRLF only; splitlines() also accepts vertical tab and NEL.
    lines = text.removeprefix("\ufeff").replace("\r\n", "\n").removesuffix("\n").split("\n")
    for state in _STATES:
        if lines == ["[State]", f"ImageState={state}"]:
            return state
    raise ValueError("unrecognized or ambiguous image state")


def inspect_extracted(*, generation, inputs, partitions, files, variables):
    """Check normalized extraction shape and hash exact bounded bytes.

    Synthetic callers do not establish provenance; key-policy pins remain
    independently supplied to ProvisioningGate, never derived from this result.
    """
    _check_inputs(inputs)
    if type(generation) is not int or not 1 <= generation <= 3:
        raise ValueError("invalid stopped launch generation")
    if type(partitions) is not tuple or len(partitions) != 3:
        raise ValueError("unexpected GPT partition count")
    end = 33
    for part, role in zip(partitions, _PARTITION_TYPES):
        if (type(part) is not Partition or part.type_guid != role
                or type(part.first_lba) is not int or type(part.last_lba) is not int
                or not end < part.first_lba <= part.last_lba < inputs.disk.size // 512 - 33):
            raise ValueError("unexpected GPT role, bounds or overlap")
        end = part.last_lba
    sizes = tuple((part.last_lba - part.first_lba + 1) * 512 for part in partitions)
    if sizes[:2] != (300 * _MIB, 16 * _MIB) or sizes[2] < 32 * 1024 * _MIB:
        raise ValueError("unexpected candidate partition sizes")
    esp, _, windows = (part.first_lba for part in partitions)
    expected = {(esp, "EFI/Microsoft/Boot/bootmgfw.efi"): 16 * _MIB,
                (esp, "EFI/Microsoft/Boot/BCD"): 16 * _MIB,
                (windows, "Windows/System32/ntoskrnl.exe"): 32 * _MIB,
                (windows, "Windows/Setup/State/State.ini"): 4096}
    task = (windows, "Windows/System32/Tasks/OrkWorksQualification")
    probe = (windows, "ProgramData/OrkWorksQualification/claude-guest-isolation.ps1")
    completion = {task: 64 * 1024, probe: _MIB}
    allowed = expected | completion
    observed = {}
    if type(files) is not tuple or not len(expected) <= len(files) <= len(allowed):
        raise ValueError("unexpected extracted file count")
    for file in files:
        if (type(file) is not File or type(file.partition_lba) is not int or type(file.path) is not str):
            raise ValueError("invalid extracted file record")
        key = (file.partition_lba, file.path)
        if key not in allowed or key in observed:
            raise ValueError("unexpected or duplicate extracted path")
        observed[key] = _bounded_bytes(file.data, allowed[key])
    if not expected.keys() <= observed.keys():
        raise ValueError("missing boot or installed-image file")
    state = _state(observed[(windows, "Windows/Setup/State/State.ini")])
    if observed.keys() != (allowed if state == _STATES[-1] else expected).keys():
        raise ValueError("partial or unexpected completion evidence")
    if type(variables) is not tuple or len(variables) != len(_KEY_NAMES):
        raise ValueError("missing or ambiguous key-policy inventory")
    hashes = {}
    total = 0
    for variable in variables:
        if (type(variable) is not Variable or type(variable.guid) is not str or type(variable.name) is not str
                or type(variable.attributes) is not int or variable.attributes != 0x27):
            raise ValueError("unexpected key-policy record or attributes")
        key = (variable.guid, variable.name)
        if key not in _KEY_NAMES or key in hashes:
            raise ValueError("unexpected or duplicate key-policy identity")
        data = _bounded_bytes(variable.data, inputs.variables.size)
        total += len(data)
        if total > inputs.variables.size:
            raise ValueError("key-policy values exceed variable store capacity")
        hashes[key] = sha256(data).hexdigest()
    return StoppedEvidence(generation, inputs, state, True, True, True,
                           tuple(hashes[key] for key in _KEY_NAMES),
                           sha256(observed[task]).hexdigest() if task in observed else None,
                           sha256(observed[probe]).hexdigest() if probe in observed else None)
