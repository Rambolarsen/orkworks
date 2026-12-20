"""Compare a disposable scanner-only executable with the existing scan mode."""
import filecmp
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
import unittest

MANIFEST = Path(__file__).resolve().parents[1] / "Cargo.toml"
MODE = "--git-context-scan"
PREFIX = "ORKWORKS_GIT_CONTEXT "


def build():
    output = subprocess.check_output([
        "cargo", "build", "--locked", "--profile", "scanner-qualification",
        "--manifest-path", str(MANIFEST),
        "--bin", "orkworksd", "--bin", "orkworks-git-scanner",
        "--features", "git-scanner-worker",
        "--message-format=json-render-diagnostics",
    ], text=True)
    artifacts = {}
    for line in output.splitlines():
        event = json.loads(line)
        if event["reason"] == "compiler-artifact" and event.get("executable"):
            artifacts[event["target"]["name"]] = Path(event["executable"])
    return artifacts["orkworksd"], artifacts["orkworks-git-scanner"]


class Scanner(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.sidecar, cls.worker = build()
        if cls.worker.samefile(cls.sidecar) or filecmp.cmp(cls.worker, cls.sidecar, shallow=False):
            raise AssertionError("scanner must be a distinct executable")

    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.repo = self.root / "work tree ø"
        self.repo.mkdir()
        self.env = dict(HOME=str(self.root), GIT_CONFIG_NOSYSTEM="1",
                        GIT_CEILING_DIRECTORIES=str(self.root), PATH=os.defpath)

    def run_tool(self, *args):
        return subprocess.run(args, cwd=self.root, env=self.env, timeout=5,
                              stdin=subprocess.DEVNULL, capture_output=True, text=True)

    def scan(self, binary):
        result = self.run_tool(binary, MODE, self.repo)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result.stderr, "")
        line = result.stdout.strip()
        self.assertTrue(line.startswith(PREFIX))
        self.assertLessEqual(len(result.stdout.encode()), 65536)
        return json.loads(line[len(PREFIX):])

    def compare(self):
        actual = self.scan(self.worker)
        self.assertEqual(actual, self.scan(self.sidecar))
        return actual

    def test_distinct_program_and_matching_git_results(self):
        self.assertIsNone(self.compare()["repo_root"])
        self.run_tool("git", "init", "-q", self.repo).check_returncode()
        self.assertFalse(self.compare()["dirty"])
        (self.repo / "change").write_text("synthetic\n", encoding="utf-8")
        changed = self.compare()
        self.assertEqual(Path(changed["repo_root"]).resolve(), self.repo)
        self.assertTrue(changed["dirty"])
        self.assertEqual(changed["changed_files"], 1)
        self.assertEqual(changed["line_changes"], {"additions": 1, "deletions": 0})

    def test_only_scan_mode_with_one_path_is_accepted(self):
        for args in ((), ("--unknown", self.repo), (MODE,), (MODE, self.repo, "extra")):
            with self.subTest(args=args):
                result = self.run_tool(self.worker, *args)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
                self.assertEqual(result.stderr, "")


if __name__ == "__main__":
    unittest.main()
