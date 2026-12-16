"""Tests for .harness/lib/{proc,result,secrets,lockfile_hygiene}.py and runner contract."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from ctypes import wintypes as wt
from pathlib import Path
from unittest import mock

from lib import (
    eol_hygiene,
    install_gitleaks,
    lockfile_hygiene,
    proc,
    python_static,
    result,
    secrets as gitleaks_secrets,
    source_loc,
    worktree,
)
from markturbo_tools import checks, cli, privacy, win32_core
from markturbo_tools.native.visual import capture as visual_capture
from markturbo_tools.native.win32_desktop import Win32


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
            payload = b"H" * 1024 + b"M" * 2048 + b"T" * 1024
            path.write_bytes(payload)
            with (
                mock.patch.object(proc, "MAX_CAPTURE_BYTES", 1024),
                mock.patch.object(proc, "HEAD_KEEP_BYTES", 256),
                mock.patch.object(proc, "TAIL_KEEP_BYTES", 256),
            ):
                text = proc._read_temp_output(path)
            self.assertIn("captured output truncated", text)
            self.assertTrue(text.startswith("H" * 256))
            self.assertTrue(text.endswith("T" * 256))
            self.assertNotIn("MMMM", text)

    def test_resolve_executable_handles_relative_path_without_dereferencing_symlink(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            venv_bin = root / ".venv" / "bin"
            venv_bin.mkdir(parents=True)
            real_exe = root / "real_python.exe"
            real_exe.write_bytes(b"")
            link_exe = venv_bin / "python.exe"
            try:
                os.symlink(real_exe, link_exe)
            except OSError:
                # Fallback when Developer Mode / symlink privilege is absent on Windows:
                # verify relative path still resolves via abspath.
                link_exe.write_bytes(b"")
            rel = os.path.join(".venv", "bin", "python.exe")
            old_cwd = os.getcwd()
            try:
                os.chdir(root)
                resolved = proc.resolve_executable(rel)
            finally:
                os.chdir(old_cwd)
            self.assertIsNotNone(resolved)
            self.assertEqual(os.path.normcase(resolved or ""), os.path.normcase(os.path.abspath(link_exe)))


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

    def test_gitleaks_fails_closed_when_zero_files_are_staged(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            (root / ".gitleaks.toml").write_text("title = 'test'\n", encoding="utf-8")
            (root / ".gitignore").write_text(".gitleaks.toml\n.gitignore\n", encoding="utf-8")
            with mock.patch.object(
                gitleaks_secrets, "resolve_executable", return_value=sys.executable
            ):
                res = gitleaks_secrets.run(result.CheckContext(root=root, ci=True))
            self.assertEqual(res.status, "FAIL")
            self.assertTrue(res.setup_error)
            self.assertIn("0 working-tree files staged", res.detail)

    def test_worktree_staging_rejects_symlink_escaping_repo_root(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            outside = base / "outside.txt"
            outside.write_text("external\n", encoding="utf-8")
            repo = base / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "--quiet"], cwd=repo, check=True)
            with (
                mock.patch.object(worktree, "list_working_tree_paths", return_value=(["escape.txt"], None)),
                mock.patch.object(worktree, "canonical_path", side_effect=lambda p: str(outside) if Path(p).name == "escape.txt" else os.path.realpath(str(p))),
            ):
                staged, error = worktree.stage_working_tree(repo, base / "dest")
            self.assertEqual(staged, 0)
            self.assertIsNotNone(error)
            self.assertIn("escapes repository root", error or "")

    def test_gitleaks_end_to_end_detects_synthetic_secret_and_ignores_gitignored_file(self) -> None:
        gitleaks_bin = proc.resolve_executable("gitleaks")
        if gitleaks_bin is None:
            self.skipTest("gitleaks not installed locally")
        # Assemble a high-entropy synthetic GitHub PAT at runtime so this test file
        # stays clean while reliably triggering gitleaks' default github-pat rule.
        synthetic_secret = "ghp_" + "9kL2mN5pQ8rS1tV4wX7yZ0aB3cD6eF9gH2jK"
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            shutil.copy2(checks.ROOT / ".gitleaks.toml", root / ".gitleaks.toml")
            (root / ".gitignore").write_text("ignored_secret.txt\n", encoding="utf-8")
            (root / "clean.txt").write_text("hello world\n", encoding="utf-8")
            (root / "ignored_secret.txt").write_text(
                f"token = \"{synthetic_secret}\"\n", encoding="utf-8"
            )
            # Gitignored secret must pass while tracked/untracked clean files are scanned.
            clean_res = gitleaks_secrets.run(result.CheckContext(root=root, ci=True))
            self.assertEqual(clean_res.status, "PASS", clean_res.detail)

            # Untracked non-ignored file containing synthetic secret must fail.
            (root / "leak.txt").write_text(
                f"token = \"{synthetic_secret}\"\n", encoding="utf-8"
            )
            leak_res = gitleaks_secrets.run(result.CheckContext(root=root, ci=True))
            self.assertEqual(leak_res.status, "FAIL")
            self.assertIn("leak(s) found", leak_res.detail)
            # Redacted diagnostics must never echo the raw secret value.
            self.assertNotIn(synthetic_secret, "\n".join(leak_res.lines))

    def test_lockfile_hygiene_rejects_corporate_feeds_non_public_registries_and_sha1(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            lock = root / "uv.lock"
            lock.write_text(
                'source = { registry = "https://packagefeedproxy.microsoft.io/pypi/simple/" }\n'
                'source = { registry = "https://artifacts.dev.azure.com/org/_packaging/feed/pypi/simple/" }\n'
                'source = { registry = "https://internal.microsoft.io/pypi/simple/" }\n'
                'source = { registry = "https://mirror.example.org/pypi/simple/" }\n'
                'integrity = "sha1-dGVzdGhhc2g="\n',
                encoding="utf-8",
            )
            subprocess.run(["git", "add", "uv.lock"], cwd=root, check=True)
            res = lockfile_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res.status, "FAIL")
            joined = "\n".join(res.lines)
            self.assertIn("packagefeedproxy.microsoft.io", joined)
            self.assertIn("artifacts.dev.azure.com", joined)
            self.assertIn("internal.microsoft.io", joined)
            self.assertIn("non-public registry URL https://mirror.example.org/pypi/simple/", joined)
            self.assertIn("sha1-dGVzdGhhc2g=", joined)

    def test_repo_lockfiles_pass_hygiene_check(self) -> None:
        res = lockfile_hygiene.run(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(res.status, "PASS", res.lines)

    def test_lockfile_hygiene_rejects_ms_feed_domain_in_isolation(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            lock = root / "uv.lock"
            lock.write_text(
                'source = { registry = "https://ms-feed.example.invalid/pypi/simple/" }\n',
                encoding="utf-8",
            )
            subprocess.run(["git", "add", "uv.lock"], cwd=root, check=True)
            res = lockfile_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res.status, "FAIL")
            joined = "\n".join(res.lines)
            self.assertIn("corporate feed ms-feed.example.invalid", joined)
            self.assertNotIn("non-public registry URL", joined)


class SourceLocGuardTests(unittest.TestCase):
    def test_boundary_1000_passes_and_1001_fails_including_workflows_and_skips_vendor(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            (root / "src").mkdir()
            (root / "vendor" / "third_party").mkdir(parents=True)
            (root / ".github" / "workflows").mkdir(parents=True)

            # Exactly 1,000 lines passes; vendor > 1,000 lines is skipped.
            (root / "src" / "exact.py").write_text("x = 1\n" * 1000, encoding="utf-8")
            (root / "vendor" / "third_party" / "big.rs").write_text("// ok\n" * 1500, encoding="utf-8")
            (root / ".github" / "workflows" / "ci.yml").write_text("name: ci\n" * 1000, encoding="utf-8")
            res_ok = source_loc.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_ok.status, "PASS", res_ok.lines)

            # 1,001 lines in a Python file must fail.
            (root / "src" / "over.py").write_text("x = 1\n" * 1001, encoding="utf-8")
            res_py = source_loc.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_py.status, "FAIL")
            self.assertIn("src/over.py: 1001 lines", "\n".join(res_py.lines))
            (root / "src" / "over.py").unlink()

            # 1,001 lines in a GitHub workflow YAML must also fail.
            (root / ".github" / "workflows" / "ci.yml").write_text("name: ci\n" * 1001, encoding="utf-8")
            res_yml = source_loc.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_yml.status, "FAIL")
            self.assertIn(".github/workflows/ci.yml: 1001 lines", "\n".join(res_yml.lines))

    def test_repo_handwritten_sources_are_within_1000_loc(self) -> None:
        res = source_loc.run(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(res.status, "PASS", res.lines)


class EolHygieneGuardTests(unittest.TestCase):
    def test_rejects_crlf_and_raw_cr_in_i_none_file_and_skips_fixtures_and_binaries(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            subprocess.run(["git", "config", "core.autocrlf", "false"], cwd=root, check=True)
            (root / ".gitattributes").write_text(
                "* text=auto eol=lf\nfixtures/** -text\n*.bin binary\n",
                encoding="utf-8",
                newline="\n",
            )
            (root / "fixtures").mkdir()
            (root / "fixtures" / "crlf.md").write_bytes(b"line1\r\nline2\r\n")
            (root / "asset.bin").write_bytes(b"\x00\x01\r\n\x02")
            (root / "clean.py").write_bytes(b"a = 1\nb = 2\n")
            (root / "single_line.txt").write_bytes(b"no-newline-ok")
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            res_ok = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_ok.status, "PASS", res_ok.lines)

            # Working-tree CRLF must fail.
            (root / "clean.py").write_bytes(b"a = 1\r\nb = 2\r\n")
            res_crlf = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_crlf.status, "FAIL")
            self.assertIn("clean.py", "\n".join(res_crlf.lines))
            (root / "clean.py").write_bytes(b"a = 1\nb = 2\n")

            # Raw CR inside an `i/none` single-line file must also fail.
            (root / "single_line.txt").write_bytes(b"bare-cr\rinside")
            res_cr = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_cr.status, "FAIL")
            self.assertIn("single_line.txt", "\n".join(res_cr.lines))

    def test_allows_tracked_file_deleted_in_working_tree_while_checking_index(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            subprocess.run(["git", "config", "core.autocrlf", "false"], cwd=root, check=True)
            (root / ".gitattributes").write_text("* text=auto eol=lf\n", encoding="utf-8", newline="\n")
            deleted = root / "deleted.py"
            deleted.write_bytes(b"a = 1\nb = 2\n")
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            # Delete without staging so git ls-files --eol reports `i/lf w/`.
            deleted.unlink()
            res = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res.status, "PASS", res.lines)

    def test_rejects_bare_cr_text_staged_under_text_auto_despite_git_i_minus_text(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            subprocess.run(["git", "config", "core.autocrlf", "false"], cwd=root, check=True)
            (root / ".gitattributes").write_text("* text=auto eol=lf\n", encoding="utf-8", newline="\n")
            # Genuine binary file without binary gitattribute must still be skipped (NUL byte).
            (root / "opaque.dat").write_bytes(b"\x00\x01\r\n\x02")
            # Bare-CR text file: Git classifies this as `i/-text w/-text` under `* text=auto eol=lf`.
            bare_cr = root / "bare_cr.py"
            bare_cr.write_bytes(b"x=1\ry=2\r")
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            res = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res.status, "FAIL")
            joined = "\n".join(res.lines)
            self.assertIn("bare_cr.py", joined)
            self.assertNotIn("opaque.dat", joined)

    def test_rejects_bare_cr_in_non_ascii_filename_via_nul_delimited_eol_output(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            subprocess.run(["git", "init", "--quiet"], cwd=root, check=True)
            subprocess.run(["git", "config", "core.autocrlf", "false"], cwd=root, check=True)
            subprocess.run(["git", "config", "core.quotepath", "true"], cwd=root, check=True)
            (root / ".gitattributes").write_text("* text=auto eol=lf\n", encoding="utf-8", newline="\n")
            non_ascii = root / "中文.py"
            non_ascii.write_bytes(b"x=1\ny=2\n")
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            res_ok = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_ok.status, "PASS", res_ok.lines)

            # Bare CR in working tree and after staging must both be caught despite core.quotepath=true.
            non_ascii.write_bytes(b"x=1\ry=2\r")
            res_wt = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_wt.status, "FAIL")
            self.assertIn("中文.py", "\n".join(res_wt.lines))

            subprocess.run(["git", "add", "中文.py"], cwd=root, check=True)
            res_idx = eol_hygiene.run(result.CheckContext(root=root, ci=False))
            self.assertEqual(res_idx.status, "FAIL")
            self.assertIn("中文.py", "\n".join(res_idx.lines))

    def test_repo_tracked_text_files_pass_eol_hygiene(self) -> None:
        res = eol_hygiene.run(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(res.status, "PASS", res.lines)


class PythonStaticGuardTests(unittest.TestCase):
    def test_ruff_and_pyright_pass_on_repo_harness(self) -> None:
        ruff_res = python_static.run_ruff(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(ruff_res.status, "PASS", ruff_res.lines)
        pyright_res = python_static.run_pyright(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(pyright_res.status, "PASS", pyright_res.lines)

    def test_ruff_fails_closed_when_missing(self) -> None:
        with mock.patch.object(python_static, "_resolve_tool", return_value=None):
            res = python_static.run_ruff(result.CheckContext(root=checks.ROOT, ci=False))
        self.assertEqual(res.status, "FAIL")
        self.assertTrue(res.setup_error)


class GitleaksInstallerTests(unittest.TestCase):
    def test_detect_target_maps_all_ci_platforms(self) -> None:
        self.assertEqual(install_gitleaks.detect_target("Linux", "x86_64"), ("linux", "x64"))
        self.assertEqual(install_gitleaks.detect_target("Linux", "aarch64"), ("linux", "arm64"))
        self.assertEqual(install_gitleaks.detect_target("Darwin", "arm64"), ("darwin", "arm64"))
        self.assertEqual(install_gitleaks.detect_target("Windows", "AMD64"), ("windows", "x64"))
        self.assertEqual(install_gitleaks.detect_target("Windows", "ARM64"), ("windows", "arm64"))

    def test_verify_sha256_and_extract_tar_and_zip(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            tar_path = root / "gitleaks.tar.gz"
            bin_src = root / "gitleaks"
            bin_src.write_bytes(b"fake-linux-binary")
            with tarfile.open(tar_path, "w:gz") as tar:
                tar.add(bin_src, arcname="gitleaks")
            digest = install_gitleaks.sha256_file(tar_path)
            install_gitleaks.verify_sha256(tar_path, digest)
            with self.assertRaisesRegex(RuntimeError, "SHA-256 mismatch"):
                install_gitleaks.verify_sha256(tar_path, "0" * 64)
            tar_asset = install_gitleaks.ReleaseAsset("gitleaks.tar.gz", digest, "tar.gz", "gitleaks")
            extracted = install_gitleaks.extract_binary(tar_path, tar_asset, root / "out-tar")
            self.assertEqual(extracted.read_bytes(), b"fake-linux-binary")

            zip_path = root / "gitleaks.zip"
            with zipfile.ZipFile(zip_path, "w") as zf:
                zf.writestr("gitleaks.exe", b"fake-win-binary")
            zip_asset = install_gitleaks.ReleaseAsset(
                "gitleaks.zip", install_gitleaks.sha256_file(zip_path), "zip", "gitleaks.exe"
            )
            extracted_win = install_gitleaks.extract_binary(zip_path, zip_asset, root / "out-zip")
            self.assertEqual(extracted_win.read_bytes(), b"fake-win-binary")

            gh_path = root / "github_path.txt"
            self.assertTrue(
                install_gitleaks.register_github_path(root / "out-zip", str(gh_path))
            )
            self.assertEqual(gh_path.read_text(encoding="utf-8").strip(), str(root / "out-zip"))


class Win32StructConsistencyTests(unittest.TestCase):
    def test_win32_core_geometry_types_are_standard_wintypes(self) -> None:
        self.assertIs(win32_core.RECT, wt.RECT)
        self.assertIs(win32_core.POINT, wt.POINT)
        self.assertIs(win32_core.FILETIME, wt.FILETIME)
        self.assertIs(visual_capture.RECT, wt.RECT)
        self.assertIs(visual_capture.POINT, wt.POINT)

    @unittest.skipUnless(sys.platform == "win32", "Windows-only Win32 prototype check")
    def test_visual_capture_app_window_accepts_wintypes_with_declared_win32(self) -> None:
        win32 = Win32()
        hwnd = int(win32.user32.GetDesktopWindow())
        fake_win = mock.Mock(handle=hwnd)
        app_window = visual_capture.AppWindow(win32, fake_win)
        left, top, right, bottom = app_window.client_rect()
        self.assertGreaterEqual(right, left)
        self.assertGreaterEqual(bottom, top)
        width, height = app_window.window_size()
        self.assertGreaterEqual(width, 0)
        self.assertGreaterEqual(height, 0)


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
        self.assertTrue(
            {
                "diff-whitespace",
                "eol-hygiene",
                "source-loc",
                "lockfile-hygiene",
                "python-lint",
                "python-typecheck",
                "secrets",
                "tooling-tests",
                "rustfmt",
            }
            <= ids
        )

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

    def test_legacy_tier_wrappers_route_through_check_specs(self) -> None:
        seen: list[str] = []

        def fake_execute(specs: list[result.CheckSpec], _ctx: result.CheckContext):
            seen.extend(spec.id for spec in specs)
            return True, False, [], []

        with mock.patch.object(checks.check_result, "execute_checks", side_effect=fake_execute):
            checks.fast()
        self.assertEqual(
            seen,
            [spec.id for spec in checks.specs_for_tier("fast")],
        )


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
