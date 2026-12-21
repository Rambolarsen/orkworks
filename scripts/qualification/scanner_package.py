"""Private, read-only macOS test-package diagnostic. Never authorizes release."""
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys
from datetime import datetime, timezone
from tempfile import TemporaryDirectory


class Blocked(Exception):
    pass


def require(condition, reason):
    if not condition:
        raise Blocked("blocked-" + reason)


def tool(*args):
    return subprocess.run(list(map(str, args)), stdin=subprocess.DEVNULL,
                          capture_output=True, check=True, timeout=30)


def metadata(data):
    result = plistlib.loads(data)
    require(isinstance(result, dict), "metadata")
    return result


def check_signature(path, identifier, team, claims, certificates=None):
    with TemporaryDirectory() as directory:
        prefix = Path(directory) / "cert"
        extra = ["--extract-certificates=" + str(prefix)] if certificates is not None else []
        result = tool("/usr/bin/codesign", "--display", "--verbose=4", "--entitlements",
                      "-", "--xml", *extra, path)
        lines = result.stderr.decode().splitlines()
        identifiers = [line for line in lines if line.startswith("Identifier=")]
        teams = [line for line in lines if line.startswith("TeamIdentifier=")]
        directories = [line for line in lines if line.startswith("CodeDirectory ")]
        require(identifiers == ["Identifier=" + identifier] and teams == ["TeamIdentifier=" + team],
                "identity")
        require(len(directories) == 1 and
                re.match(r"CodeDirectory .* flags=0x[0-9a-f]+\([^)]*\bruntime\b", directories[0]),
                "runtime")
        signed = metadata(result.stdout) if result.stdout else {}
        require(signed == claims, "claims")
        if certificates is not None:
            leaf = (Path(directory) / "cert0").read_bytes()
            require(leaf and leaf in certificates, "certificate")


def inspect(app, expected):
    require(isinstance(expected, dict) and set(expected) == {"team", "prefix", "sidecar", "scanner"}
            and all(isinstance(v, str) and re.fullmatch(r"[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*", v)
                    for v in expected.values()), "settings")
    team, prefix = expected["team"], expected["prefix"]
    parent, worker = expected["sidecar"], expected["scanner"]
    require(parent != worker and parent != "ai.orkworks.desktop.sidecar", "settings")
    require(app.suffix == ".app" and not app.is_symlink(), "layout")
    app = app.resolve(strict=True)
    require(str(app).isprintable(), "layout")
    contents = app / "Contents"
    sidecar = contents / "Helpers/OrkWorksSidecar.app"
    scanner = contents / "Helpers/OrkWorksGitScanner"
    nested = sidecar / "Contents"
    binary = nested / "MacOS/orkworksd"
    profile = nested / "embedded.provisionprofile"
    old = contents / "Resources/orkworksd"
    require(not os.path.lexists(old), "layout")
    for file in (contents / "Info.plist", nested / "Info.plist", profile, binary, scanner):
        require(file.is_file() and file.resolve() == file and file.stat().st_nlink == 1, "layout")
    require(all(os.access(f, os.X_OK) for f in (binary, scanner)), "layout")

    outer = metadata((contents / "Info.plist").read_bytes())
    info = metadata((nested / "Info.plist").read_bytes())
    require(info.get("CFBundlePackageType") == "APPL" and info.get("CFBundleExecutable") == "orkworksd"
            and info.get("CFBundleIdentifier") == parent, "bundle")
    for field in ("CFBundleVersion", "CFBundleShortVersionString"):
        require(isinstance(info.get(field), str) and info[field] and info[field] == outer.get(field),
                "version")

    for path in (app, sidecar, scanner):
        tool("/usr/bin/codesign", "--verify", "--strict", path)
    data = metadata(tool("/usr/bin/security", "cms", "-D", "-i", profile).stdout)
    expires = data.get("ExpirationDate")
    require(isinstance(expires, datetime) and expires > datetime.now(timezone.utc).replace(tzinfo=None), "expiry")
    for field, value in (("TeamIdentifier", team), ("ApplicationIdentifierPrefix", prefix)):
        require(isinstance(data.get(field), list) and value in data[field], "profile")
    claims = {"com.apple.application-identifier": prefix + "." + parent,
              "com.apple.developer.team-identifier": team}
    allowed = data.get("Entitlements")
    require(isinstance(allowed, dict) and all(allowed.get(k) == v for k, v in claims.items()),
            "profile")
    certificates = data.get("DeveloperCertificates")
    require(isinstance(certificates, list) and certificates, "certificate")
    check_signature(sidecar, parent, team, claims, certificates)
    check_signature(scanner, worker, team, {})
    return "metadata-consistent-only"


def main(args):
    if len(args) != 1:
        print("usage: scanner_package.py TEST.app < private-settings.json")
        return 2
    try:
        result = inspect(Path(args[0]), json.load(sys.stdin))
    except Blocked as error:
        print(error)
        return 1
    except Exception:
        # Native errors, malformed plists and paths can include private data.
        print("blocked-tool-or-input")
        return 1
    print(result)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
