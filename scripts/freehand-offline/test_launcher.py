import json
import os
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock

import launch
from edit_fixture import EditFailure, git, init_repo, verify_edit


class LauncherTests(unittest.TestCase):
    def test_launcher_ignores_python_startup_from_inherited_paths(self):
        with TemporaryDirectory() as temporary:
            path = Path(temporary)
            marker = path / "inherited-startup"
            (path / "sitecustomize.py").write_text(f"from pathlib import Path\nPath({str(marker)!r}).touch()\n")
            subprocess.run([launch.KIT / "launch.py", "--help"], capture_output=True, check=True,
                           env={**os.environ, "PYTHONPATH": temporary}, timeout=10)
            self.assertFalse(marker.exists())

    def test_missing_or_invalid_receipt_fails_before_image_lookup(self):
        with TemporaryDirectory() as temporary:
            receipt = Path(temporary) / "image.iid"
            client = Mock()
            for text in (None, "latest\n", "sha256:" + ("a" * 63)):
                if text is not None:
                    receipt.write_text(text)
                with self.subTest(text=text), self.assertRaises(launch.PilotError):
                    launch.require_image(client, receipt, "recipe")
            client.assert_not_called()

    def test_image_must_match_id_platform_and_recipe(self):
        iid = "sha256:" + "a" * 64
        with TemporaryDirectory() as temporary:
            receipt = Path(temporary) / "image.iid"
            receipt.write_text(iid + "\n")
            image = {"Id": iid, "Os": "linux", "Architecture": "arm64", "Labels": {launch.RECIPE_LABEL: "recipe"}}
            client = Mock(return_value=json.dumps([image]))
            self.assertEqual(launch.require_image(client, receipt, "recipe"), iid)
            client.assert_called_once_with("image", "inspect", iid)
            image_without_prefix = {**image, "Id": iid.removeprefix("sha256:")}
            self.assertEqual(launch.require_image(Mock(return_value=json.dumps([image_without_prefix])),
                                                  receipt, "recipe"), iid)
            for changes in ({"Id": "other"}, {"Architecture": "amd64"}, {"Labels": {}}, {"Os": "windows"}):
                with self.subTest(changes=changes), self.assertRaises(launch.PilotError):
                    launch.require_image(Mock(return_value=json.dumps([{**image, **changes}])), receipt, "recipe")

    def test_platform_gate_requires_rootless_linux_arm64(self):
        for result in ("false linux arm64", "true linux amd64", "true windows arm64"):
            with self.subTest(result=result), self.assertRaises(launch.PilotError):
                launch.require_rootless(Mock(return_value=result))
        launch.require_rootless(Mock(return_value="true linux arm64\n"))

    def test_run_command_avoids_pull_network_host_mounts_and_privilege(self):
        arguments = launch.container_args("sha256:" + "a" * 64, "components", "fixture")
        for flag in ("--pull=never", "--network=none", "--read-only", "--user=65532:65532",
                     "--http-proxy=false", "--cap-drop=ALL", "--image-volume=ignore", "--rm",
                     "--tmpfs=/run/secrets:ro,mode=755", "--kill-after=5s"):
            self.assertIn(flag, arguments)
        self.assertFalse(any(arg.startswith(("--mount", "--volume", "--env-host", "--privileged")) for arg in arguments))
        self.assertNotIn("-it", arguments)
        self.assertIn("-it", launch.container_args("image", "interactive", "fixture"))


class DiffTests(unittest.TestCase):
    def test_exact_git_change_is_required(self):
        with TemporaryDirectory() as temporary:
            work = Path(temporary) / "repo"
            init_repo(work)
            with self.assertRaises(EditFailure):
                verify_edit(work)
            (work / "message.txt").write_bytes(b"approved\n")
            self.assertEqual(verify_edit(work), "message.txt")
            extra = work / "extra"
            extra.touch()
            with self.assertRaises(EditFailure):
                verify_edit(work)
            extra.unlink()
            git(work, "add", "message.txt")
            with self.assertRaises(EditFailure):
                verify_edit(work)


if __name__ == "__main__":
    unittest.main()
