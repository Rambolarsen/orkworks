import importlib.util
import io
import json
import os
import stat
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import patch

SCRIPT = Path(__file__).with_name("claude-hook-diagnostics.py")


def load_module():
    spec = importlib.util.spec_from_file_location("claude_hook_diagnostics", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ClaudeHookDiagnosticsTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.module = load_module()

    def test_inventory_classifies_hook_owners_without_leaking_command_strings(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project_claude = root / "repo" / ".claude"
            home_claude = root / "home" / ".claude"
            project_claude.mkdir(parents=True)
            home_claude.mkdir(parents=True)

            (project_claude / "settings.json").write_text(json.dumps({
                "hooks": {
                    "Stop": [{"hooks": [{"type": "command", "command": "bash \"$CLAUDE_PROJECT_DIR/scripts/doc-check.sh\""}]}]
                }
            }), encoding="utf-8")
            (project_claude / "settings.local.json").write_text(json.dumps({
                "hooks": {
                    "UserPromptSubmit": [{
                        "matcher": "*",
                        "hooks": [{
                            "type": "command",
                            "command": "/bin/bash",
                            "args": [
                                "/Users/private/.orkworks/hook-scripts/report-harness-event.sh",
                                "--marker", "orkworks:harness-integration:v2:claude-code",
                                "--event", "UserPromptSubmit",
                            ],
                        }],
                    }]
                }
            }), encoding="utf-8")
            (home_claude / "settings.json").write_text(json.dumps({
                "hooks": {
                    "PreToolUse": [{
                        "matcher": "*",
                        "hooks": [{"type": "command", "command": "/Users/private/bin/custom-hook --secret=abc"}],
                    }]
                }
            }), encoding="utf-8")

            report = self.module.collect_diagnostics(
                event="UserPromptSubmit",
                workspace_root=root / "repo",
                home_dir=root / "home",
                probe=False,
            )
            self.assertEqual(report["event"], "UserPromptSubmit")
            self.assertEqual(len(report["matches"]), 1)
            self.assertEqual(report["matches"][0]["owner"], "orkworks-managed")
            self.assertEqual(report["matches"][0]["sourceScope"], "workspace-local")
            serialized = json.dumps(report)
            self.assertNotIn("/Users/private", serialized)
            self.assertNotIn("--secret=abc", serialized)

            pre_report = self.module.collect_diagnostics(
                event="PreToolUse",
                workspace_root=root / "repo",
                home_dir=root / "home",
                probe=False,
            )
            self.assertEqual(len(pre_report["matches"]), 1)
            self.assertEqual(pre_report["matches"][0]["owner"], "external")
            self.assertEqual(pre_report["matches"][0]["sourceScope"], "user")

    def test_synthetic_failure_before_reporter_startup_is_classified_pre_startup(self):
        with tempfile.TemporaryDirectory() as tmp:
            missing_binary = str(Path(tmp) / "does-not-exist-binary")
            missing_script = str(Path(tmp) / "missing-reporter.sh")
            non_exec = Path(tmp) / "not-executable.sh"
            non_exec.write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
            non_exec.chmod(0o600)

            for hook_entry, expected_exit in [
                ({"type": "command", "command": missing_binary}, 127),
                ({"type": "command", "command": "/bin/bash", "args": [missing_script, "--event", "UserPromptSubmit"]}, 127),
                ({"type": "command", "command": str(non_exec)}, 126),
            ]:
                with self.subTest(hook_entry=hook_entry):
                    outcome = self.module.probe_hook(hook_entry, event="UserPromptSubmit", timeout=5)
                    self.assertEqual(outcome["event"], "UserPromptSubmit")
                    self.assertEqual(outcome["stage"], "pre-startup")
                    self.assertEqual(outcome["exitCode"], expected_exit)
                    self.assertEqual(set(outcome.keys()), {"event", "stage", "exitCode", "stderrPresent"})

    def test_synthetic_failure_during_processing_distinguishes_stage_and_redacts_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / "failing-reporter.sh"
            script.write_text(
                "#!/usr/bin/env bash\n"
                "echo 'SECRET_STDOUT_TOKEN'\n"
                "echo 'SECRET_STDERR_TOKEN' >&2\n"
                "exit 3\n",
                encoding="utf-8",
            )
            script.chmod(script.stat().st_mode | stat.S_IXUSR)

            outcome = self.module.probe_hook(
                {"type": "command", "command": "/bin/bash", "args": [str(script), "--event", "UserPromptSubmit"]},
                event="UserPromptSubmit",
                timeout=5,
            )
            self.assertEqual(outcome["event"], "UserPromptSubmit")
            self.assertEqual(outcome["stage"], "processing")
            self.assertEqual(outcome["exitCode"], 3)
            self.assertTrue(outcome["stderrPresent"])
            self.assertEqual(set(outcome.keys()), {"event", "stage", "exitCode", "stderrPresent"})
            serialized = json.dumps(outcome)
            self.assertNotIn("SECRET_STDOUT_TOKEN", serialized)
            self.assertNotIn("SECRET_STDERR_TOKEN", serialized)

    def test_synthetic_success_reports_ok_stage_and_zero_exit(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / "ok-reporter.sh"
            script.write_text("#!/usr/bin/env bash\ncat >/dev/null\nexit 0\n", encoding="utf-8")
            script.chmod(script.stat().st_mode | stat.S_IXUSR)

            outcome = self.module.probe_hook(
                {"type": "command", "command": str(script)},
                event="PreToolUse",
                timeout=5,
            )
            self.assertEqual(outcome, {
                "event": "PreToolUse",
                "stage": "ok",
                "exitCode": 0,
                "stderrPresent": False,
            })

    def test_malformed_settings_file_is_reported_without_crashing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project_claude = root / "repo" / ".claude"
            project_claude.mkdir(parents=True)
            (project_claude / "settings.local.json").write_text("{not-json", encoding="utf-8")

            report = self.module.collect_diagnostics(
                event="UserPromptSubmit",
                workspace_root=root / "repo",
                home_dir=root / "home",
                probe=False,
            )
            statuses = {s["sourceScope"]: s["status"] for s in report["sources"]}
            self.assertEqual(statuses["workspace-local"], "malformed")

    def test_shell_command_uses_claude_project_dir_and_strips_orkworks_tokens(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            home = root.resolve() / "home"
            home.mkdir()
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            hook = scripts_dir / "check.sh"
            hook.write_text(
                "#!/usr/bin/env bash\n"
                '[ "$HOME" = "$CLAUDE_PROJECT_DIR/home" ] || exit 8\n'
                '[ -z "${ORKWORKS_REPORT_TOKEN+x}${OPENAI_API_KEY+x}${GH_TOKEN+x}${UNRELATED_SECRET+x}" ] || exit 9\n',
                encoding="utf-8",
            )
            hook.chmod(hook.stat().st_mode | stat.S_IXUSR)

            with patch.dict(os.environ, {
                "HOME": str(home), "PATH": "/usr/bin:/bin",
                "ORKWORKS_REPORT_TOKEN": "synthetic", "OPENAI_API_KEY": "synthetic",
                "GH_TOKEN": "synthetic", "UNRELATED_SECRET": "",
            }, clear=True):
                outcome = self.module.probe_hook(
                    {"type": "command", "command": "bash \"$CLAUDE_PROJECT_DIR/scripts/check.sh\""},
                    event="Stop",
                    timeout=5,
                    workspace_root=root,
                )
            self.assertEqual(outcome, {"event": "Stop", "stage": "ok", "exitCode": 0, "stderrPresent": False})

    def test_timeout_is_classified_without_leaking_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / "orphan-wrote.txt"
            hook_entry = {
                "type": "command",
                "command": f"(sleep 0.35; echo leaked > '{marker}') & sleep 10",
            }
            outcome = self.module.probe_hook(hook_entry, event="UserPromptSubmit", timeout=0.15)
            self.assertEqual(outcome, {
                "event": "UserPromptSubmit",
                "stage": "timeout",
                "exitCode": None,
                "stderrPresent": False,
            })
            import time
            time.sleep(0.45)
            self.assertFalse(marker.exists(), "timed-out probe left descendant process alive")

    def test_relative_hook_path_resolves_against_selected_workspace(self):
        with tempfile.TemporaryDirectory() as tmp:
            workspace = Path(tmp) / "other-workspace"
            scripts_dir = workspace / "scripts"
            scripts_dir.mkdir(parents=True)
            ok_script = scripts_dir / "ok.sh"
            ok_script.write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
            ok_script.chmod(ok_script.stat().st_mode | stat.S_IXUSR)

            outcome = self.module.probe_hook(
                {"type": "command", "command": "/bin/bash", "args": ["scripts/ok.sh"]},
                event="UserPromptSubmit",
                timeout=5,
                workspace_root=workspace,
            )
            self.assertEqual(outcome, {"event": "UserPromptSubmit", "stage": "ok", "exitCode": 0, "stderrPresent": False})

    def test_command_string_preserves_shell_builtins_and_env_assignments(self):
        for cmd in ("command true", "HOOK_DIAG_FLAG=1 true"):
            with self.subTest(cmd=cmd):
                outcome = self.module.probe_hook(
                    {"type": "command", "command": cmd},
                    event="UserPromptSubmit",
                    timeout=5,
                )
                self.assertEqual(outcome, {"event": "UserPromptSubmit", "stage": "ok", "exitCode": 0, "stderrPresent": False})

    def test_non_utf8_stderr_bytes_do_not_crash_probe(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / "binary-stderr.sh"
            script.write_text(
                "#!/usr/bin/env bash\n"
                "printf '\\377\\376' >&2\n"
                "exit 3\n",
                encoding="utf-8",
            )
            script.chmod(script.stat().st_mode | stat.S_IXUSR)
            outcome = self.module.probe_hook(
                {"type": "command", "command": "/bin/bash", "args": [str(script)]},
                event="UserPromptSubmit",
                timeout=5,
            )
            self.assertEqual(outcome, {
                "event": "UserPromptSubmit",
                "stage": "processing",
                "exitCode": 3,
                "stderrPresent": True,
            })

    def test_relative_workspace_argument_normalizes_claude_project_dir(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            scripts_dir = repo / "scripts"
            scripts_dir.mkdir(parents=True)
            ok_script = scripts_dir / "ok.sh"
            ok_script.write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
            ok_script.chmod(ok_script.stat().st_mode | stat.S_IXUSR)

            previous_cwd = os.getcwd()
            try:
                os.chdir(root)
                outcome = self.module.probe_hook(
                    {"type": "command", "command": "bash \"$CLAUDE_PROJECT_DIR/scripts/ok.sh\""},
                    event="Stop",
                    timeout=5,
                    workspace_root="repo",
                )
            finally:
                os.chdir(previous_cwd)
            self.assertEqual(outcome, {"event": "Stop", "stage": "ok", "exitCode": 0, "stderrPresent": False})

    def test_powershell_execution_policy_bypass_is_not_treated_as_script_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / "report-harness-event.ps1"
            script.write_text("exit 0\n", encoding="utf-8")
            existing_argv = [
                "powershell.exe", "-NoProfile", "-NonInteractive",
                "-ExecutionPolicy", "Bypass", "-File", str(script),
                "-Marker", "orkworks:harness-integration:v2:claude-code",
            ]
            missing_argv = [
                "powershell.exe", "-NoProfile", "-NonInteractive",
                "-ExecutionPolicy", "Bypass", "-File", str(Path(tmp) / "missing.ps1"),
            ]
            self.assertFalse(self.module._missing_script_for_shell(existing_argv))
            self.assertTrue(self.module._missing_script_for_shell(missing_argv))

    def test_timeout_preserves_stderr_presence(self):
        outcome = self.module.probe_hook(
            {"type": "command", "command": "printf 'hook failed\\n' >&2; sleep 10"},
            event="UserPromptSubmit",
            timeout=0.15,
        )
        self.assertEqual(outcome, {
            "event": "UserPromptSubmit",
            "stage": "timeout",
            "exitCode": None,
            "stderrPresent": True,
        })

    def test_bash_option_value_is_consumed_before_script_check(self):
        with tempfile.TemporaryDirectory() as tmp:
            workspace = Path(tmp)
            scripts_dir = workspace / "scripts"
            scripts_dir.mkdir()
            ok_script = scripts_dir / "ok.sh"
            ok_script.write_text("#!/usr/bin/env bash\nexit 0\n", encoding="utf-8")
            ok_script.chmod(ok_script.stat().st_mode | stat.S_IXUSR)

            outcome = self.module.probe_hook(
                {"type": "command", "command": "/bin/bash", "args": ["-o", "errexit", "scripts/ok.sh"]},
                event="UserPromptSubmit",
                timeout=5,
                workspace_root=workspace,
            )
            self.assertEqual(outcome, {"event": "UserPromptSubmit", "stage": "ok", "exitCode": 0, "stderrPresent": False})

    def test_invalid_utf8_settings_file_is_marked_malformed_without_aborting(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project_claude = root / "repo" / ".claude"
            home_claude = root / "home" / ".claude"
            project_claude.mkdir(parents=True)
            home_claude.mkdir(parents=True)
            (project_claude / "settings.local.json").write_bytes(b"\xff\xfe")
            (home_claude / "settings.json").write_text(json.dumps({"hooks": {}}), encoding="utf-8")

            report = self.module.collect_diagnostics(
                event="UserPromptSubmit",
                workspace_root=root / "repo",
                home_dir=root / "home",
                probe=False,
            )
            statuses = {s["sourceScope"]: s["status"] for s in report["sources"]}
            self.assertEqual(statuses["workspace-local"], "malformed")
            self.assertEqual(statuses["user"], "ok")

    def test_cli_outputs_bounded_json(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            output = io.StringIO()
            with patch.object(
                self.module.sys,
                "argv",
                [str(SCRIPT), "--event", "UserPromptSubmit", "--workspace", str(root), "--home", str(root)],
            ), redirect_stdout(output), redirect_stderr(io.StringIO()):
                code = self.module.main()
            self.assertEqual(code, 0)
            parsed = json.loads(output.getvalue())
            self.assertEqual(parsed["event"], "UserPromptSubmit")
            self.assertEqual(parsed["matches"], [])


if __name__ == "__main__":
    unittest.main()
