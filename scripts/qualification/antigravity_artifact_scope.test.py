import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import shutil
import tempfile
import unittest

SCRIPT = Path(__file__).with_name("antigravity_artifact_scope.py")
spec = importlib.util.spec_from_file_location("artifact_scope", SCRIPT)
scope = importlib.util.module_from_spec(spec)
spec.loader.exec_module(scope)

ROOT = "11111111-1111-4111-8111-111111111111"
CHILD = "22222222-2222-4222-8222-222222222222"
PEER = "33333333-3333-4333-8333-333333333333"
KEY = b"x" * 32
SENSITIVE = "fixture-secret-do-not-retain"


class ArtifactScopeTests(unittest.TestCase):
    def payload(self, identity, **extra):
        result = {
            "conversationId": identity,
            "artifactDirectoryPath": f"/fixture-home/.gemini/antigravity-cli/brain/{identity}",
            "workspacePaths": ["/fixture-workspace"],
            "cwd": "/fixture-workspace",
            "lastUserInput": SENSITIVE,
            "transcriptPath": "/private/" + SENSITIVE,
        }
        result.update(extra)
        return result

    def record(self, identity, phase="root", **extra):
        return scope.reduce_payload(
            "PreInvocation", self.payload(identity, **extra), KEY, phase,
            Path("/fixture-workspace"), Path("/fixture-home"),
        )

    def test_private_tags_are_repeatable_only_with_same_key_and_domain(self):
        first = scope.tag(KEY, ROOT)
        self.assertEqual(first, scope.tag(KEY, ROOT))
        self.assertNotEqual(first, scope.tag(b"y" * 32, ROOT))
        self.assertNotEqual(first, scope.tag(KEY, ROOT, b"report-session:"))
        self.assertNotEqual(first, scope.tag(KEY, CHILD))
        self.assertNotIn(ROOT, first)

    def test_known_ids_are_equality_tags_never_root_authority(self):
        root = self.record(ROOT, invocationNum=0)
        child = self.record(CHILD, "child", invocationNum=0, parentConversationId=ROOT)
        peer = self.record(PEER, "peer", invocationNum=0)
        output = scope.summarize([child, peer, root], {
            "root": scope.tag(KEY, ROOT), "child": scope.tag(KEY, CHILD),
            "peer": scope.tag(KEY, PEER),
        })
        self.assertEqual([r["conversation"] for r in output["events"]],
                         ["child", "peer", "root"])
        self.assertEqual(output["events"][0]["parentConversation"], "root")
        self.assertEqual(output["rootScope"], "unverified")
        self.assertEqual(output["authority"], "diagnostic-only")
        self.assertTrue(all(r["artifactDirectoryMatches"] for r in output["events"]))
        encoded = json.dumps([root, child, peer, output])
        for value in (ROOT, CHILD, PEER, SENSITIVE, "/fixture-home", "/fixture-workspace"):
            self.assertNotIn(value, encoded)

    def test_child_sharing_report_session_is_visible_but_not_root_proof(self):
        session = "44444444-4444-4444-8444-444444444444"
        root = scope.reduce_payload("SessionStart", self.payload(ROOT), KEY, "root",
                                    Path("/fixture-workspace"), Path("/fixture-home"),
                                    session_id=session, report_token_present=True)
        child = scope.reduce_payload("SessionStart", self.payload(CHILD), KEY, "child",
                                     Path("/fixture-workspace"), Path("/fixture-home"),
                                     session_id=session, report_token_present=True)
        peer = scope.reduce_payload("SessionStart", self.payload(PEER), KEY, "peer",
                                    Path("/fixture-workspace"), Path("/fixture-home"),
                                    session_id="55555555-5555-4555-8555-555555555555")
        result = scope.summarize([child, peer, root], {
            "root": scope.tag(KEY, ROOT), "child": scope.tag(KEY, CHILD),
            "peer": scope.tag(KEY, PEER),
        })
        self.assertEqual([row["sameReportSessionAsRoot"] for row in result["events"]],
                         [True, False, True])
        self.assertTrue(result["events"][0]["reportTokenPresent"])
        self.assertNotIn(session, json.dumps([root, child, result]))
        self.assertEqual(result["rootScope"], "unverified")
        second_root = {**root, "reportSessionTag": peer["reportSessionTag"]}
        ambiguous = scope.summarize([root, second_root, child], {
            "root": scope.tag(KEY, ROOT), "child": scope.tag(KEY, CHILD),
        })
        self.assertTrue(ambiguous["rootReportSessionAmbiguous"])
        self.assertTrue(all(r["sameReportSessionAsRoot"] is None for r in ambiguous["events"]))

    def test_prepared_hook_cli_is_silent_and_report_is_sanitized(self):
        run = subprocess.run([sys.executable, "-B", str(SCRIPT), "prepare"],
                             text=True, capture_output=True, check=True)
        root = Path(run.stdout.splitlines()[0].split(": ", 1)[1])
        self.addCleanup(shutil.rmtree, root)
        self.assertEqual(root.stat().st_mode & 0o077, 0)
        config = json.loads((root / "workspace/.agents/hooks.json").read_text())
        self.assertEqual(set(config["orkworks-artifact-fixture-only"]), set(scope.EVENTS))
        script = root / "collector.py"
        payload = self.payload(ROOT, workspacePaths=[str(root / "workspace")])
        env = {**os.environ, "ORKWORKS_SESSION_ID": PEER, "ORKWORKS_REPORT_TOKEN": SENSITIVE}
        for input_text in (json.dumps(payload), "{"):
            result = subprocess.run([sys.executable, "-I", "-S", "-B", str(script),
                                     "record", "SessionStart"],
                                    text=True, input=input_text, capture_output=True, env=env)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, "", ""))
        report = subprocess.run([sys.executable, "-B", str(script), "report"],
                                text=True, capture_output=True, check=True)
        data = json.loads(report.stdout)
        self.assertEqual(data["events"][0]["conversation"], "unmarked")
        self.assertTrue(data["events"][1]["invalidPayload"])
        self.assertNotIn(ROOT, report.stdout)
        self.assertNotIn(PEER, report.stdout)
        self.assertNotIn(SENSITIVE, report.stdout)
        for receipt in (root / "state").glob("event-*.json"):
            self.assertNotIn(SENSITIVE, receipt.read_text())
            self.assertNotIn(ROOT, receipt.read_text())

    def test_missing_discriminators_and_wrong_directory_are_negative_evidence(self):
        record = self.record(ROOT, artifactDirectoryPath="/fixture-home/foreign",
                             workspacePaths=["/other"], invocationNum=True)
        result = scope.summarize([record], {"root": scope.tag(KEY, ROOT)})
        event = result["events"][0]
        self.assertFalse(event["artifactDirectoryMatches"])
        self.assertFalse(event["workspaceMatches"])
        self.assertIsNone(event["firstInvocation"])
        self.assertNotIn("parentConversationId", event["knownFields"])
        self.assertEqual(event["parentConversation"], "unavailable")

    def test_malformed_and_duplicate_payloads_are_rejected_without_echo(self):
        for raw in (b"[]", b'{"conversationId":"a","conversationId":"b"}', b"x" * (scope.MAX_INPUT + 1)):
            with self.subTest(raw_length=len(raw)), self.assertRaises(ValueError):
                scope.parse_payload(raw)
        with self.assertRaises(ValueError):
            self.record("../" + SENSITIVE)

    def test_mark_reads_only_known_synthetic_pair_and_rejects_links(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            directory = home / ".gemini" / "antigravity-cli" / "brain" / ROOT
            directory.mkdir(parents=True)
            nonce = "fixture-nonce"
            name, body = scope.marker("root", nonce)
            (directory / name).write_bytes(body)
            metadata = directory / (name + ".metadata.json")
            metadata.write_text(json.dumps({
                "summary": SENSITIVE, "updatedAt": "2026-12-06T00:00:00Z",
                "requestFeedback": True, "userFacing": True,
            }))
            result = scope.verify_marker(home, ROOT, "root", nonce)
            self.assertTrue(result["bodyMatches"])
            self.assertTrue(result["observedMetadataShape"])
            self.assertTrue(result["userFacing"])
            self.assertNotIn(SENSITIVE, json.dumps(result))
            metadata.unlink()
            metadata.symlink_to(directory / name)
            with self.assertRaises(OSError):
                scope.verify_marker(home, ROOT, "root", nonce)
            metadata.unlink()
            os.link(directory / name, metadata)
            with self.assertRaises(OSError):
                scope.verify_marker(home, ROOT, "root", nonce)

    def test_root_mark_cannot_associate_an_unrelated_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp) / ".gemini" / "antigravity-cli" / "brain" / ROOT
            directory.mkdir(parents=True)
            name, _ = scope.marker("root", "fixture-nonce")
            (directory / name).write_text("not the expected synthetic marker")
            (directory / (name + ".metadata.json")).write_text('{"userFacing":true}')
            with self.assertRaises(ValueError):
                scope.verify_marker(Path(tmp), ROOT, "root", "fixture-nonce")

    def test_record_cap_and_receipts_never_echo_payload(self):
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp)
            record = self.record(ROOT, parentConversationId=CHILD)
            directory = scope.open_directory(state, private=True)
            try:
                for _ in range(scope.MAX_RECORDS + 1):
                    scope.write_receipt(directory, record)
            finally:
                os.close(directory)
            receipts = sorted(state.glob("event-*.json"))
            self.assertEqual(len(receipts), scope.MAX_RECORDS)
            self.assertTrue(all(p.stat().st_size <= scope.MAX_RECEIPT for p in receipts))
            for path in receipts:
                self.assertNotIn(ROOT, path.read_text())
                self.assertNotIn(SENSITIVE, path.read_text())
            self.assertTrue(scope.summarize([record] * scope.MAX_RECORDS, {})["limitReached"])


if __name__ == "__main__":
    unittest.main()
