"""Portable checks for the startup fixture's account-manager receipt gate."""

import contextlib
import io
from pathlib import Path
import runpy
import subprocess
import sys
import types
import unittest
from unittest.mock import Mock, patch


PATH = Path(__file__).resolve().parents[1] / "qualify-protected-codex-hosted-account-lifecycle.py"
modules = {} if "pwd" in sys.modules else {"pwd": types.ModuleType("pwd")}
with patch.dict(sys.modules, modules):
    fixture = runpy.run_path(str(PATH))
scope = fixture["qualify_account"].__globals__
UID = 502
STOCK = (
    "stock_worker_exit=0 stock_version=0.160.0 isolation=Advertised "
    "library_mount=/System/Volumes/Data hash_ms=164 "
    f"archive_sha256={scope['STOCK_ARCHIVE_DIGEST']} executable_sha256={scope['STOCK_DIGEST']} "
    "private_home=outside_system_temp identity_rechecks=passed"
)

def manager(receipt):
    text = (
        "sudo_exit=0 sudo_policy=denied\n"
        "worker_exit=0 worker_uid=502 worker_gid=20 worker_scratch=passed\n"
        f"{receipt}\n"
        "stock_cleanup=confirmed\npredelete_identity=confirmed\n"
        "delete_exit=0\nmanaged_uid=502\n"
    )
    return subprocess.CompletedProcess([], 0, text, "")


class ReceiptTests(unittest.TestCase):
    def test_startup_requires_startup_receipt(self):
        phase = Mock(return_value=manager(STOCK))
        with patch.dict(scope, {"run_phase": phase}), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(RuntimeError, "invalid deletion receipt"):
                scope["qualify_account"](PATH, "a"*40, PATH.parent, stock=True, startup=True)
        phase.assert_called_once()

    def test_complete_startup_receipt_binds_fresh_account_verifier(self):
        proof = STOCK + scope["STARTUP_RECEIPT_SUFFIX"]
        phase = Mock(side_effect=[manager(proof),
                                  subprocess.CompletedProcess([], 0, scope["CLEAR_REMOVAL"]+"\n", "")])
        with patch.dict(scope, {"run_phase": phase}), contextlib.redirect_stdout(io.StringIO()):
            scope["qualify_account"](PATH, "a"*40, PATH.parent, stock=True, startup=True)
        self.assertEqual(phase.call_args_list[0].args[2], ["a"*40, str(PATH.parent), True, True])
        self.assertEqual(phase.call_args_list[1].args[1], "--verify-removal")
        self.assertEqual(phase.call_args_list[1].args[2][-1], UID)

    def test_stock_mode_does_not_accept_startup_receipt(self):
        phase = Mock(return_value=manager(STOCK + scope["STARTUP_RECEIPT_SUFFIX"]))
        with patch.dict(scope, {"run_phase": phase}), contextlib.redirect_stdout(io.StringIO()):
            with self.assertRaisesRegex(RuntimeError, "invalid deletion receipt"):
                scope["qualify_account"](PATH, "a"*40, PATH.parent, stock=True)
        phase.assert_called_once()


if __name__ == "__main__":
    unittest.main()
