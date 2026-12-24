"""Exercise guarded merged-PR cleanup with real Git for Windows in disposable repos."""
import ctypes
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

HELPER = Path(__file__).with_name("finish-pr.sh").resolve()


@unittest.skipUnless(os.name == "nt", "Git for Windows long-path qualification")
class WindowsCleanupTests(unittest.TestCase):
    def setUp(self):
        # Use the extended directory name for Python's own fixture disposal.
        # Git receives the ordinary path so its path handling is exercised.
        temp_root = Path(tempfile.gettempdir()).resolve()
        prefix = "\\\\?\\"
        self.fixture = tempfile.TemporaryDirectory(
            prefix="orkworks-finish-pr-win-", dir=prefix + str(temp_root),
        )
        self.addCleanup(self.fixture.cleanup)
        self.root = Path(self.fixture.name.removeprefix(prefix)).resolve()
        self.repo = self.root / "repo"
        self.worktree = self.root / "feature"
        self.unrelated = self.root / "unrelated"
        self.bash = shutil.which("bash.exe")
        self.assertIsNotNone(self.bash, "Git for Windows bin must be on PATH")
        self.git("init", "-q", "--initial-branch=main", self.repo)
        self.git("-C", self.repo, "config", "user.name", "Cleanup fixture")
        self.git("-C", self.repo, "config", "user.email", "fixture@example.invalid")
        self.git("-C", self.repo, "config", "core.longpaths", "false")
        (self.repo / ".gitignore").write_text("node_modules/\n", encoding="utf-8")
        (self.repo / "README.md").write_text("synthetic\n", encoding="utf-8")
        self.git("-C", self.repo, "add", ".gitignore", "README.md")
        self.git("-C", self.repo, "commit", "-qm", "baseline")
        self.head = self.git("-C", self.repo, "rev-parse", "HEAD").stdout.strip()
        self.git("-C", self.repo, "worktree", "add", "-qb", "feature", self.worktree)
        self.git("-C", self.repo, "worktree", "add", "-qb", "unrelated", self.unrelated)

        # Only synthetic metadata is returned. The real helper checks it before
        # calling the real Git executable against these disposable worktrees.
        self.bin = self.root / "bin"
        self.bin.mkdir()
        (self.bin / "gh").write_bytes(b"""#!/usr/bin/env bash
set -euo pipefail
case "$1 $2" in
  'repo view') printf '%s\\n' 'Rambolarsen/orkworks' ;;
  'pr view') printf '%s\\n' 435 MERGED main feature "$FIXTURE_HEAD" Rambolarsen/orkworks false ;;
  'pr list') printf '%s\\n' verified ;;
  *) exit 99 ;;
esac
""")

    def git(self, *args, check=True):
        return subprocess.run(
            ["git", *map(str, args)], text=True, capture_output=True,
            check=check, timeout=30,
        )

    def run_helper(self, helper=HELPER):
        env = dict(os.environ)
        env["PATH"] = str(self.bin) + os.pathsep + env["PATH"]
        env["FIXTURE_HEAD"] = self.head
        return subprocess.run(
            [self.bash, str(helper), "435"], cwd=self.repo, env=env,
            text=True, capture_output=True, stdin=subprocess.DEVNULL, timeout=30,
        )

    def registered(self, worktree):
        inventory = self.git("-C", self.repo, "worktree", "list", "--porcelain").stdout
        return f"worktree {worktree.as_posix()}" in inventory.splitlines()

    def branch_exists(self, branch):
        return self.git(
            "-C", self.repo, "show-ref", "--verify", "--quiet", f"refs/heads/{branch}",
            check=False,
        ).returncode == 0

    def assert_unrelated_preserved(self):
        self.assertTrue(self.unrelated.is_dir())
        self.assertTrue(self.registered(self.unrelated))
        self.assertTrue(self.branch_exists("unrelated"))
        self.assertEqual(
            self.git("-C", self.unrelated, "rev-parse", "HEAD").stdout.strip(), self.head,
        )

    def ignored_long_file(self):
        nested = self.worktree / "node_modules"
        # Several individually valid components exceed the Win32 MAX_PATH
        # limit in aggregate, reproducing the nested pnpm cache shape.
        for index in range(5):
            nested /= f"package-{index}-" + "a" * 48
        leaf = nested / "fixture.txt"
        self.assertGreater(len(str(leaf)), 260)
        extended = Path("\\\\?\\" + str(leaf))
        extended.parent.mkdir(parents=True)
        extended.write_text("owned synthetic data", encoding="utf-8")
        self.assertEqual(
            self.git("-C", self.worktree, "status", "--porcelain", "--untracked-files=all").stdout,
            "",
        )
        return extended

    def test_clean_long_path_worktree_is_removed_without_persisting_git_config(self):
        self.ignored_long_file()
        result = self.run_helper()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse(self.worktree.exists())
        self.assertFalse(self.registered(self.worktree))
        self.assertFalse(self.branch_exists("feature"))
        self.assert_unrelated_preserved()
        self.assertEqual(
            self.git("-C", self.repo, "config", "--local", "--get", "core.longpaths").stdout.strip(),
            "false",
        )

    def test_signed_out_cli_uses_windows_python_and_preserves_guards(self):
        self.git("-C", self.repo, "remote", "add", "origin", "https://github.com/Rambolarsen/orkworks.git")
        (self.bin / "gh").write_bytes(b"#!/usr/bin/env bash\nexit 4\n")
        (self.bin / "python3").write_bytes(b"#!/usr/bin/env bash\necho unexpected-python3 >&2\nexit 99\n")
        helper = self.root / HELPER.name
        shutil.copyfile(HELPER, helper)
        # Run the real public helper with only the HTTP transport replaced.
        public = HELPER.with_name("finish_pr_public.py")
        (self.root / public.name).write_text("""
import io, json, os, urllib.request
from pathlib import Path

def offline(url, timeout):
    repo = {"full_name": "Rambolarsen/orkworks", "private": False}
    endpoint = "https://api.github.com/repos/Rambolarsen/orkworks/pulls"
    if url == endpoint + "/435":
        data = {"number": 435, "state": "closed", "merged": True,
                "base": {"repo": repo, "ref": "main"},
                "head": {"repo": repo, "ref": "feature", "sha": os.environ["FIXTURE_HEAD"]}}
    elif url == endpoint + "?state=open&head=Rambolarsen%3Afeature&per_page=100":
        data = [{"number": 436}] if Path("busy").exists() else []
    else:
        raise AssertionError(url)
    response = io.BytesIO(json.dumps(data).encode())
    response.status, response.headers, response.geturl = 200, {}, lambda: url
    return response

urllib.request.urlopen = offline
""" + public.read_text(encoding="utf-8"), encoding="utf-8")
        self.ignored_long_file()
        busy = self.repo / "busy"
        busy.touch()
        result = self.run_helper(helper)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("absence of open PRs", result.stderr, repr(result))
        self.assertTrue(self.registered(self.worktree))
        self.assertTrue(self.branch_exists("feature"))
        busy.unlink()
        result = self.run_helper(helper)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse(self.worktree.exists())
        self.assertFalse(self.registered(self.worktree))
        self.assertFalse(self.branch_exists("feature"))
        self.assert_unrelated_preserved()

    def test_dirty_worktree_with_long_ignored_path_is_retained(self):
        ignored = self.ignored_long_file()
        dirty = self.worktree / "uncommitted.txt"
        dirty.write_text("preserve me", encoding="utf-8")
        result = self.run_helper()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("uncommitted changes", result.stderr)
        self.assertTrue(ignored.is_file())
        self.assertTrue(dirty.is_file())
        self.assertTrue(self.registered(self.worktree))
        self.assertTrue(self.branch_exists("feature"))
        self.assert_unrelated_preserved()

    def test_failed_removal_does_not_delete_the_branch(self):
        ignored = self.ignored_long_file()
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        create_file = kernel.CreateFileW
        create_file.argtypes = [
            ctypes.c_wchar_p, ctypes.c_ulong, ctypes.c_ulong, ctypes.c_void_p,
            ctypes.c_ulong, ctypes.c_ulong, ctypes.c_void_p,
        ]
        create_file.restype = ctypes.c_void_p
        close_handle = kernel.CloseHandle
        close_handle.argtypes = [ctypes.c_void_p]
        close_handle.restype = ctypes.c_int
        # Deny delete sharing on this one owned synthetic file. Git must fail
        # independently of path-length support and leave the branch intact.
        handle = create_file(str(ignored), 0x80000000, 3, None, 3, 0, None)
        self.assertNotEqual(handle, ctypes.c_void_p(-1).value, ctypes.get_last_error())
        try:
            result = self.run_helper()
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertTrue(ignored.is_file())
            self.assertTrue(self.branch_exists("feature"))
            self.assert_unrelated_preserved()
        finally:
            self.assertTrue(close_handle(handle))


if __name__ == "__main__":
    unittest.main(verbosity=2)
