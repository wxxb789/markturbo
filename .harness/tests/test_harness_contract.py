"""Tests for .harness/lib/{proc,result,secrets,lockfile_hygiene}.py and runner contract."""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from lib import lockfile_hygiene, proc, result, secrets as gitleaks_secrets
from markturbo_tools import checks, cli, privacy


class ProcSafetyTests(unittest.TestCase):
    def test_creation_flags_on_windows_prevent_console_windows_and_isolate_group(self) -> None:
        if sys.platform == "win32":
            flags = proc.creation_flags()
            self.assertTrue(flags & subprocess.CREATE_NO_WINDOW)
            self.assertTrue(flags & subprocess.CREATE_NEW_PROCESS_GROUP)
        else:
            self.assertEqual(proc.creation_flags(), 0)

    def test_refuses_windows_batch_shims_without_shell(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            shim = root / "tool.cmd"
            shim.write_text("@echo hi\n", encoding="utf-8")
            with (
                mock.patch.object(proc.sys, "platform", "win32"),
                mock.patch.object(proc, "resolve_executable", return_value=str(shim)),
            ):
                outcome = proc.run_cmd(["tool"], root, timeout=5.0)
            self.assertTrue(outcome.setup_error)
            self.assertIn("refusing Windows batch shim", outcome.stderr)

    def test_timeout_terminates_process_and_reports_timed_out(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            outcome = proc.run_cmd(
                [sys.executable, "-c", "import time; time.sleep(30)"],
                root,
                timeout=0.5,
            )
            self.assertTrue(outcome.timed_out)
            self.assertEqual(outcome.returncode, -1)
            self.assertIn("timed out", outcome.timeout_detail)

    def test_captures_output_with_crlf_normalized_and_truncates_oversized_output(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            path = root / "big.txt"
            payload = b"A" * 2048
            path.write_bytes(payload)
            with (
                mock.patch.object(proc, "MAX_CAPTURE_BYTES", 1024),
                mock.patch.object(proc, "TAIL_KEEP_BYTES", 256),
            ):
                text = proc._read_temp_output(path)
            self.assertIn("captured output truncated", text)
            self.assertTrue(text.endswith("A" * 256))


class SecretsAndLockfileTests(unittest.TestCase):
    def test_gitleaks_fails_closed_when_config_is_missing(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            ctx = result.CheckContext(root=Path(temporary), ci=False)
            res = gitleaks_secrets.run(ctx)
            self.assertEqual(res.status, "FAIL")
            self.assertTrue(res.setup_error)
            self.assertIn("missing committed gitleaks config", res.detail)

    def test_gitleaks_skips_locally_and_fails_in_ci_when_binary_missing(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / ".gitleaks.toml").write_text("title = 'test'\n", encoding="utf-8")
            with mock.patch.object(gitleaks_secrets, "resolve_executable", return_value=None):
                local_res = gitleaks_secrets.run(result.CheckContext(root=root, ci=False))
                ci_res = gitleaks_secrets.run(result.CheckContext(root=root, ci=True))
            self.assertEqual(local_res.status, "SKIP")
            self.assertEqual(ci_res.status, "FAIL")
            self.assertIn("CI=true", ci_res.detail)

    def test_lockfile_hygiene_rejects_corporate_feeds_and_sha1_hashes(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            lock = root / "uv.lock"
            lock.write_text(
                'source = { registry = "https://packagefeedproxy.microsoft.io/pypi/simple/" }\n'
                'integrity = "sha1-dGVzdGhhc2g="\n',
                encoding="utf-8",
            )
            subprocess.run(["git", "add", "uv.lock"], cwd=root, check=True)
            res = lockfile_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res.status, "FAIL")
            joined = "\n".join(res.lines)
            self.assertIn("packagefeedproxy.microsoft.io", joined)
            self.assertIn("sha1-dGVzdGhhc2g=", joined)

    def test_repo_lockfiles_pass_hygiene_check(self) -> None:
        res = lockfile_hygiene.run(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(res.status, "PASS", res.lines)


class RunnerContractTests(unittest.TestCase):
    def test_check_list_human_and_json_contract(self) -> None:
        text = checks.format_check_list()
        self.assertIn("groups:", text)
        self.assertIn("lockfile-hygiene", text)
        self.assertIn("secrets", text)

        payload = json.loads(checks.format_check_list(as_json=True))
        self.assertEqual(payload["schema_version"], 1)
        self.assertEqual(payload["groups"], list(checks.CHECKS))
        ids = {entry["id"] for entry in payload["checks"]}
        self.assertTrue({"diff-whitespace", "lockfile-hygiene", "secrets", "tooling-tests", "rustfmt"} <= ids)

    def test_required_skip_rewrites_to_fail_and_optional_skip_emits_partial(self) -> None:
        ctx = result.CheckContext(root=checks.ROOT)
        req_skip = result.CheckSpec(
            "req-skip", "Required", ("fast",), lambda _c: result.CheckResult("SKIP", "missing"), required=True
        )
        ok, _setup, _partial, executed = result.execute_checks([req_skip], ctx)
        self.assertFalse(ok)
        self.assertEqual(executed[0].status, "FAIL")

        opt_skip = result.CheckSpec(
            "opt-skip", "Optional", ("fast",), lambda _c: result.CheckResult("SKIP", "no tool"), required=False
        )
        req_pass = result.CheckSpec(
            "req-pass", "Pass", ("fast",), lambda _c: result.CheckResult("PASS", "ok"), required=True
        )
        ok2, _setup2, partial2, executed2 = result.execute_checks([req_pass, opt_skip], ctx)
        self.assertTrue(ok2)
        self.assertEqual(partial2, ["opt-skip"])
        human = result.render_human(ok2, partial2, executed2)
        self.assertIn("Timing (slowest first):", human)
        self.assertIn("GATE: PASS (partial: opt-skip)", human)
        payload = json.loads(result.render_json(ok2, partial2, executed2))
        self.assertEqual(payload["schema_version"], 1)
        self.assertTrue(payload["ok"])
        self.assertEqual(payload["partial"], ["opt-skip"])

    def test_zero_executed_checks_fails_closed(self) -> None:
        ctx = result.CheckContext(root=checks.ROOT)
        opt_skip = result.CheckSpec(
            "only-skip", "Optional", ("fast",), lambda _c: result.CheckResult("SKIP", "missing"), required=False
        )
        ok, _setup, partial, executed = result.execute_checks([opt_skip], ctx)
        self.assertFalse(ok)
        self.assertIn("GATE: FAIL (no checks executed)", result.render_human(ok, partial, executed))

    def test_mt_check_list_from_temp_directory(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            completed = subprocess.run(
                [sys.executable, str(checks.HARNESS / "mt.py"), "check", "--list", "--json"],
                cwd=temporary,
                capture_output=True,
                text=True,
                encoding="utf-8",
                check=False,
            )
        self.assertEqual(completed.returncode, 0, completed.stderr)
        payload = json.loads(completed.stdout)
        self.assertEqual(payload["schema_version"], 1)

    def test_mt_check_without_tier_or_list_exits_two(self) -> None:
        completed = subprocess.run(
            [sys.executable, str(checks.HARNESS / "mt.py"), "check"],
            cwd=checks.ROOT,
            capture_output=True,
            text=True,
            encoding="utf-8",
            check=False,
        )
        self.assertEqual(completed.returncode, 2)


class PrivacySentinelContractTests(unittest.TestCase):
    def test_empty_sentinels_return_explicit_skip_locally_and_fail_in_ci(self) -> None:
        outcome = privacy.scan(
            Path("missing-repository"),
            Path("missing-release-binary"),
            environment={},
        )
        self.assertEqual(outcome.status, "SKIP")
        self.assertIn("no privacy sentinel", outcome.detail)

        with self.assertRaisesRegex(privacy.PrivacyScanError, "CI=true"):
            privacy.scan(
                Path("missing-repository"),
                Path("missing-release-binary"),
                environment={"CI": "true"},
            )


if __name__ == "__main__":
    unittest.main()
