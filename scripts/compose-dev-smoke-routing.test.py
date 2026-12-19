import fnmatch
import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
WORKFLOW = REPO_ROOT / ".github" / "workflows" / "compose-dev-smoke.yml"


def extract_pr_paths(text):
    match = re.search(
        r"(?m)^  pull_request:\n(?:    .*\n)*?    paths:\n((?:      - .+\n)+)",
        text,
    )
    if not match:
        raise AssertionError("missing pull_request.paths block in compose-dev-smoke.yml")
    paths = []
    for line in match.group(1).splitlines():
        entry = line.strip()
        if entry.startswith("- "):
            paths.append(entry[2:].strip().strip("'\""))
    return paths


def matches_any_pattern(changed_path, patterns):
    for pattern in patterns:
        if pattern.endswith("/**"):
            prefix = pattern[:-3]
            if changed_path.startswith(prefix + "/"):
                return True
        elif fnmatch.fnmatchcase(changed_path, pattern):
            return True
    return False


class ComposeDevSmokeRoutingTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.text = WORKFLOW.read_text(encoding="utf-8")
        cls.patterns = extract_pr_paths(cls.text)

    def test_lockfile_only_prs_trigger_compose_smoke(self):
        for changed in (
            "apps/desktop/pnpm-lock.yaml",
            "crates/orkworksd/Cargo.lock",
        ):
            with self.subTest(changed=changed):
                self.assertTrue(matches_any_pattern(changed, self.patterns))

    def test_manifest_and_patch_prs_trigger_compose_smoke(self):
        for changed in (
            "apps/desktop/package.json",
            "apps/desktop/pnpm-workspace.yaml",
            "apps/desktop/patches/@xterm__xterm@6.0.0.patch",
            "apps/desktop/scripts/setup-electron.mjs",
            "crates/orkworksd/Cargo.toml",
            "rust-toolchain.toml",
        ):
            with self.subTest(changed=changed):
                self.assertTrue(matches_any_pattern(changed, self.patterns))

    def test_nvmrc_only_pr_triggers_compose_smoke(self):
        self.assertTrue(matches_any_pattern(".nvmrc", self.patterns))

    def test_smoke_test_only_prs_trigger_compose_smoke(self):
        for changed in (
            "apps/desktop/tests/api.test.ts",
            "crates/orkworksd/tests/live_paste_transport.rs",
        ):
            with self.subTest(changed=changed):
                self.assertTrue(matches_any_pattern(changed, self.patterns))

    def test_unrelated_prs_do_not_trigger_compose_smoke(self):
        for changed in (
            "README.md",
            "docs/agents/index.md",
            "apps/desktop/src/App.tsx",
            "crates/orkworksd/src/main.rs",
        ):
            with self.subTest(changed=changed):
                self.assertFalse(matches_any_pattern(changed, self.patterns))

    def test_workflow_validates_compose_node_against_nvmrc(self):
        check_marker = "bash scripts/toolchain-versions.sh --check-node"
        install_marker = "pnpm --dir apps/desktop install --frozen-lockfile"
        self.assertIn(check_marker, self.text)
        self.assertLess(self.text.index(check_marker), self.text.index(install_marker))

    def test_native_desktop_ci_reads_nvmrc(self):
        for rel in (".github/workflows/pr-ci.yml", ".github/workflows/main-ci.yml"):
            with self.subTest(workflow=rel):
                text = (REPO_ROOT / rel).read_text(encoding="utf-8")
                desktop_start = text.index("\n  desktop:\n")
                rust_start = text.index("\n  rust:\n")
                desktop_block = text[desktop_start:rust_start]
                self.assertIn("node-version-file: .nvmrc", desktop_block)
                self.assertNotRegex(desktop_block, r"(?m)^\s+node-version:\s*")

    def test_all_workflows_setup_node_from_nvmrc(self):
        workflows_dir = REPO_ROOT / ".github" / "workflows"
        total = 0
        for wf in sorted(workflows_dir.glob("*.yml")):
            text = wf.read_text(encoding="utf-8")
            setup_blocks = re.findall(
                r"(?m)^([ \t]*)- uses: actions/setup-node@[^\n]+\n((?:^\1  [^\n]*\n)*)",
                text,
            )
            for idx, (_indent, block) in enumerate(setup_blocks, start=1):
                total += 1
                with self.subTest(workflow=wf.name, setup_node=idx):
                    self.assertRegex(block, r"(?m)^\s+node-version-file:\s*\.nvmrc\s*$")
                    self.assertNotRegex(block, r"(?m)^\s+node-version:\s*")
        self.assertGreaterEqual(total, 15)

    def test_windows_appx_workflow_triggers_on_nvmrc(self):
        appx_text = (REPO_ROOT / ".github" / "workflows" / "windows-appx-test.yml").read_text(encoding="utf-8")
        self.assertTrue(matches_any_pattern(".nvmrc", extract_pr_paths(appx_text)))

    def test_workflow_preserves_fresh_volumes_and_clean_tracked_files_check(self):
        self.assertIn("COMPOSE_PROJECT_NAME: orkworks-dev-smoke-${{ github.run_id }}-${{ github.run_attempt }}", self.text)
        self.assertRegex(self.text, r"(?m)if: always\(\)\n\s+run: docker compose down --volumes")
        self.assertRegex(self.text, r"(?m)if: always\(\)\n\s+run: git diff --exit-code")


if __name__ == "__main__":
    unittest.main()
