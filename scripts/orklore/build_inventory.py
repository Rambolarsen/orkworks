"""Check the fixed #4162 offline ZIP. Never extract, execute or grant access."""

import argparse
import hashlib
import io
import json
import stat
import zipfile
from pathlib import Path


REVISION = "5bf694416aa428e84ef7e1510a13afdae6c74abb"
BUNDLE_SHA256 = "f8a96a0ef1f7d9475c431b34c414e2afee77358274e560a52befa44d186cbbc0"
MAX_BYTES = 50 * 1024 * 1024

# Frozen independently of any file or checksum list in the supplied archive.
PINS = {
    "SOURCE_REVISION": hashlib.sha256((REVISION + "\n").encode()).hexdigest(),
    "scripts/orklore/offline_controller.rs": "d42f69ea7be97239b8ebc1e38e36e6b275b5705ed45168e77f1789f01e72e2ee",
    "scripts/orklore/host_assertion.rs": "5847421eea73fd8ca4d34accb7c2259dadd2911260c65339fadf4feb44dd7919",
    "scripts/orklore/guest/add.py": "1c3eafab9aa411fd3674bb233f9447d5e0d8b808c79c2b22fe7d721729c30f46",
    "scripts/orklore/guest/endpoint.py": "240042337289e0d53cf3f0070f450d508fb743ab494b46fb23679996c947e676",
    "scripts/orklore/guest/prepare.py": "5acc1858dd87f422f056838596a52f5e6c14d92f4f242bf3ea9f93742a894e70",
    "scripts/orklore/guest/requirements.txt": "6d7d4da880a6cd4e8c58b053c17f854e8dc59ac127679152be4ca0023caaee0e",
    "scripts/orklore/inputs/SHA256SUMS": "714a60329c355aee726ad3c9e64a6dc34580ee2cfa07c90056f0def450e888b5",
    "controllers/macos-arm64": "a82d73ab613a4039cfad6c6c9c9e5287f2f7ca010df1fdbfa60402dbd0f2db1d",
    "arm64/kernel": "1245bde3616020288f7ed6a823640c3207c58c67212287c139665141f95558aa",
    "arm64/initramfs.cpio": "6580b71c50405a71ccf07a6e9cec76b132a50caded13e11e83b27757e4299486",
    "arm64/inventory.json": "973f580142f05fa06ade1366aa08bd11506837a6277708d8c759e81540398b97",
    "controllers/windows-x64.exe": "002b41953c6339c0b6a55b6e7b046495bcdcac7db7f04bcc179cc5ada3f1ac3a",
    "amd64/kernel": "83c9ad01c3198d234cdf451e416bb10f969c369b04855be1b5bcf9133b0c13cd",
    "amd64/initramfs.cpio": "36e2081f4f572af6a2b37dbea27e47c5c98823b7d5c29ff8eb88bec7fc963b26",
    "amd64/inventory.json": "2f315df315b46269bed9dbd29795245bae0a4df6099e57f9255e1273ba19659e",
}


def _target(arch, controller, signing, host, missing):
    common = ["trusted controller signer", "reviewed storage recovery and test plan",
              "approved boot configuration, device restrictions and disposal procedure"]
    return {
        "execution": "blocked",
        "host": host,
        "controller_signing_at_build": signing,
        "guest": "unbooted",
        "sha256": {name: PINS[name] for name in
                   (controller, f"{arch}/kernel", f"{arch}/initramfs.cpio")},
        "verified_signer": None,
        "missing_before_prototype": common + missing,
        "missing_native_results": ["observed guest boot and privileges",
                                   "transport completion and peer isolation",
                                   "device isolation and shutdown",
                                   "two-client recovery and power interruption"],
    }


def _matches(archive):
    names = archive.namelist()
    for name, expected in PINS.items():
        if names.count(name) != 1:
            return False
        digest = hashlib.sha256()
        with archive.open(name) as member:
            for chunk in iter(lambda: member.read(1024 * 1024), b""):
                digest.update(chunk)
        if digest.hexdigest() != expected:
            return False
    return True


def inspect_bundle(path):
    """Bind all observations to the same bounded snapshot of the published ZIP."""
    try:
        if not stat.S_ISREG(path.lstat().st_mode):
            return {"integrity": "unavailable"}
        with path.open("rb") as source:
            data = source.read(MAX_BYTES + 1)
    except OSError:
        return {"integrity": "unavailable"}
    if len(data) > MAX_BYTES or hashlib.sha256(data).hexdigest() != BUNDLE_SHA256:
        return {"integrity": "archive mismatch"}
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        if not _matches(archive):
            return {"integrity": "component mismatch"}

    return {
        "integrity": "match",
        "bundle_sha256": BUNDLE_SHA256,
        "source_revision": REVISION,
        "checked_components": len(PINS),
        "shared_sha256": {name: digest for name, digest in PINS.items()
                          if name.startswith("scripts/")},
        "guest_packages": {"python3.12": "3.12.3-1ubuntu0.18",
                           "linux-image-6.8.0-155-generic": "6.8.0-155.155"},
        "synthetic_case": {"request": "two big-endian i32", "request_bytes": 8,
                           "response": "0x69 then one big-endian i32", "response_bytes": 5,
                           "deadline_seconds_exclusive": 10},
        "targets": {
            "macos-arm64": _target(
                "arm64", "controllers/macos-arm64", "ad hoc", {"os": "macOS 27.2.1 (26B131)", "Virtualization.framework": "308.2.7",
                 "vfkit": "0.6.1", "vfkit_sha256":
                 "9efae7452f740f9ecabe93d1a9c4cdab0c56000ae3b9a8456b76023854811693"},
                ["vfkit provenance", "mutual XPC identity", "guest socket binding"]),
            "windows-x64": _target(
                "amd64", "controllers/windows-x64.exe", "unsigned", None,
                ["Windows 11 and Hyper-V build", "boot medium", "VM service binding",
                 "named pipe peer identity"]),
        },
    }


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path)
    report = inspect_bundle(parser.parse_args(argv).bundle)
    print(json.dumps(report, indent=2))
    # No exit path authorizes a launch, even with matching bytes.
    return 3 if report["integrity"] == "match" else 1


if __name__ == "__main__":
    raise SystemExit(main())
