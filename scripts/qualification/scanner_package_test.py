"""Offline package diagnostics. All signing metadata is synthetic."""
import io
import json
import plistlib
import subprocess
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest.mock import patch

import scanner_package as package


class PackageTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.app = Path(tmp.name).resolve() / "Private Test.app"
        self.helpers = self.app / "Contents/Helpers"
        contents = self.helpers / "OrkWorksSidecar.app/Contents"
        self.binary = contents / "MacOS/orkworksd"
        self.worker = self.helpers / "OrkWorksGitScanner"
        self.profile = contents / "embedded.provisionprofile"
        self.binary.parent.mkdir(parents=True)
        for file in (self.worker, self.binary):
            file.touch(mode=0o700)
        self.profile.touch()
        self.settings = dict(team="TEAM", prefix="PREFIX", sidecar="test.parent",
                             scanner="test.worker")
        self.claims = {"com.apple.application-identifier": "PREFIX.test.parent",
                       "com.apple.developer.team-identifier": "TEAM"}
        self.data = dict(ExpirationDate=datetime.now(timezone.utc).replace(tzinfo=None) + timedelta(days=1),
                         ApplicationIdentifierPrefix=["PREFIX"], TeamIdentifier=["TEAM"],
                         DeveloperCertificates=[b"leaf"], Entitlements=self.claims.copy())
        self.info = dict(CFBundleVersion="12", CFBundleShortVersionString="1.2")
        (self.app / "Contents/Info.plist").write_bytes(plistlib.dumps(self.info))
        (contents / "Info.plist").write_bytes(plistlib.dumps(dict(
            self.info, CFBundlePackageType="APPL", CFBundleExecutable="orkworksd",
            CFBundleIdentifier="test.parent")))
        self.worker_claims = {}
        self.calls = []

    def tool(self, argv, **kwargs):
        self.calls.append(argv)
        self.assertIn(argv[0], ("/usr/bin/codesign", "/usr/bin/security"))
        self.assertIs(kwargs["stdin"], subprocess.DEVNULL)
        self.assertTrue(kwargs["check"])
        self.assertTrue(kwargs["timeout"])
        self.assertTrue(kwargs["capture_output"])
        out = err = b""
        if argv[0] == "/usr/bin/security":
            self.assertEqual(argv[1:], ["cms", "-D", "-i", str(self.profile)])
            out = plistlib.dumps(self.data)
        elif "--display" in argv:
            start = argv.index("--entitlements")
            self.assertEqual(argv[start:start + 3], ["--entitlements", "-", "--xml"])
            worker = argv[-1] == str(self.worker)
            claims = self.worker_claims if worker else self.claims
            out = plistlib.dumps(claims) if claims else b""
            ident = "test.worker" if worker else "test.parent"
            err = (f"Identifier={ident}\nTeamIdentifier=TEAM\n"
                   "CodeDirectory v=20500 flags=0x10000(runtime) hashes=1+1\n").encode()
            if not worker:
                option, = [arg for arg in argv if arg.startswith("--extract-certificates=")]
                Path(option.split("=", 1)[1] + "0").write_bytes(b"leaf")
        else:
            self.assertIn("--verify", argv)
            self.assertIn("--strict", argv)
        return subprocess.CompletedProcess(argv, 0, out, err)

    def run_check(self, tool=None):
        with patch.object(subprocess, "run", side_effect=tool or self.tool):
            return package.inspect(self.app, self.settings)

    def test_metadata_only_and_three_strict_checks(self):
        self.assertEqual(self.run_check(), "metadata-consistent-only")
        checked = [a[-1] for a in self.calls if "--verify" in a]
        self.assertCountEqual(checked, list(map(str, (
            self.app, self.helpers / "OrkWorksSidecar.app", self.worker))))

    def test_profile_mismatch(self):
        for field, wrong in [
                ("ExpirationDate", datetime(2001, 1, 1)), ("DeveloperCertificates", [b"other"]),
                ("TeamIdentifier", ["OTHER"]), ("ApplicationIdentifierPrefix", ["TEAM"]),
                ("Entitlements", {}), ("Entitlements", dict(self.claims, **{
                    "com.apple.application-identifier": "PREFIX.*"}))]:
            with self.subTest(field=field), patch.dict(self.data, {field: wrong}):
                self.assertRaises(package.Blocked, self.run_check)

    def test_reject_extra_claims(self):
        for claims in (self.worker_claims, self.claims):
            for key in ("keychain-access-groups", "com.apple.security.cs.allow-jit",
                        "com.apple.security.get-task-allow"):
                with self.subTest(key=key), patch.dict(claims, {key: True}):
                    self.assertRaises(package.Blocked, self.run_check)

    def test_expected_identity_must_be_explicit_and_distinct(self):
        for field, value in [("team", ""), ("prefix", "TEAM"), ("sidecar", "test.*"),
                             ("scanner", "test.parent"), ("scanner", "other.worker")]:
            with self.subTest(field=field), patch.dict(self.settings, {field: value}):
                self.assertRaises(package.Blocked, self.run_check)

    def test_no_aliases_or_legacy_sidecar(self):
        old = self.app / "Contents/Resources/orkworksd"
        old.parent.mkdir()
        old.touch()
        self.assertRaises(package.Blocked, self.run_check)
        old.unlink()
        self.worker.unlink()
        self.worker.symlink_to(self.binary)
        self.assertRaises(package.Blocked, self.run_check)
        self.assertFalse(self.calls)

    def test_reject_ambiguous_display_records(self):
        for record in (b"Identifier=test.parent", b"TeamIdentifier=OTHER",
                       b"CodeDirectory v=20400 flags=0x0(none)"):
            def duplicate(argv, **kwargs):
                result = self.tool(argv, **kwargs)
                result.stderr += record + b"\n"
                return result

            with self.subTest(record=record):
                self.assertRaises(package.Blocked, self.run_check, duplicate)

    def test_multiline_path_rejected_before_inspection(self):
        self.app = self.app.rename(self.app.with_name("test\nIdentifier=test.parent.app"))
        self.assertRaises(package.Blocked, self.run_check)
        self.assertFalse(self.calls)

    def test_hardened_runtime_required(self):
        def unhardened(argv, **kwargs):
            result = self.tool(argv, **kwargs)
            result.stderr = result.stderr.replace(b"(runtime)", b"(none)")
            return result
        self.assertRaises(package.Blocked, self.run_check, unhardened)

    def test_mismatched_build_and_missing_profile(self):
        self.info["CFBundleVersion"] = "13"
        (self.app / "Contents/Info.plist").write_bytes(plistlib.dumps(self.info))
        with self.assertRaisesRegex(package.Blocked, "blocked-version"):
            self.run_check()
        self.profile.unlink()
        with self.assertRaisesRegex(package.Blocked, "blocked-layout"):
            self.run_check()
        self.assertFalse(self.calls)

    def test_malformed_settings_never_reach_native_tools(self):
        for settings in (None, {}, dict(self.settings, team=123),
                         dict(self.settings, sidecar="ai.orkworks.desktop.sidecar")):
            with patch("sys.stdin", io.StringIO(json.dumps(settings))), \
                    patch("sys.stdout", new_callable=io.StringIO) as out, \
                    patch.object(subprocess, "run") as native:
                self.assertEqual(package.main([str(self.app)]), 1)
                self.assertEqual(out.getvalue(), "blocked-settings\n")
                native.assert_not_called()

    def test_malformed_entitlements_cannot_be_treated_as_absent(self):
        def malformed(argv, **kwargs):
            result = self.tool(argv, **kwargs)
            if "--display" in argv and argv[-1] == str(self.worker):
                result.stdout = b"private invalid plist"
            return result
        with patch.object(subprocess, "run", side_effect=malformed), \
                patch("sys.stdin", io.StringIO(json.dumps(self.settings))), \
                patch("sys.stdout", new_callable=io.StringIO) as out:
            self.assertEqual(package.main([str(self.app)]), 1)
            self.assertEqual(out.getvalue(), "blocked-tool-or-input\n")

    def test_failures_never_print_inputs(self):
        for failure in (subprocess.TimeoutExpired("private", 1), OSError("private"),
                        subprocess.CalledProcessError(1, "private", stderr=b"private")):
            with patch.object(subprocess, "run", side_effect=failure), \
                    patch("sys.stdin", io.StringIO(json.dumps(self.settings))), \
                    patch("sys.stdout", new_callable=io.StringIO) as out:
                self.assertEqual(package.main([str(self.app)]), 1)
                self.assertEqual(out.getvalue(), "blocked-tool-or-input\n")


if __name__ == "__main__":
    unittest.main()
