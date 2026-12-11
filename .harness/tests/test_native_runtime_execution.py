"""The shared native acceptance lifecycle, run through goal 02 with fake harnesses."""

from __future__ import annotations

import argparse
import contextlib
import dataclasses
import hashlib
import io
import itertools
import json
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from markturbo_tools.native import (
    evidence,
    goal03,
    goal06,
    goal07,
    lifecycle as native_lifecycle,
    runtime,
    win32 as native_win32,
)
from markturbo_tools.native import goal02 as HARNESS

from ._native_support import HASH


class PhaseTests(unittest.TestCase):
    def test_a_phase_prefixes_failures_once_and_leaves_blocks_alone(self) -> None:
        facts = {"web_security_extra_windows": []}
        with self.assertRaises(runtime.HarnessFailure) as raised:
            with runtime.phase("TAB_CLOSE"):
                raise runtime.HarnessFailure("GUARD_CARD_UIA_TIMEOUT", "TimeoutError", facts)
        self.assertEqual(raised.exception.code, "TAB_CLOSE_GUARD_CARD_UIA_TIMEOUT")
        self.assertEqual(raised.exception.detail, "TimeoutError")
        self.assertEqual(raised.exception.observations, facts)

        with self.assertRaises(runtime.HarnessFailure) as raised:
            with runtime.phase("TAB_CLOSE"):
                raise runtime.HarnessFailure("TAB_CLOSE_DONE")
        self.assertEqual(raised.exception.code, "TAB_CLOSE_DONE")

        with self.assertRaises(runtime.HarnessBlocked) as blocked:
            with runtime.phase("TAB_CLOSE"):
                raise runtime.HarnessBlocked("FOREGROUND_UNAVAILABLE")
        self.assertEqual(blocked.exception.code, "FOREGROUND_UNAVAILABLE")

    def test_a_goal_run_records_each_phase_once_and_its_counters(self) -> None:
        def passing() -> dict:
            with runtime.phase("LAUNCH"):
                with runtime.phase("LAUNCH_WINDOW"):
                    runtime.count("uia_queries")
            with runtime.phase("SAVE"):
                runtime.count("editor_reads")
                runtime.count("editor_reads")
            return {}

        def failing() -> dict:
            with runtime.phase("CLOSE"):
                raise runtime.HarnessFailure("GUARD_CARD_UIA_TIMEOUT")

        plan = dataclasses.replace(
            synthetic_plan(({}, {}, {})),
            validate_evidence=lambda value: evidence.validate_evidence(value, SYNTHETIC_CONTRACT),
            scenarios=lambda _harness: (passing, failing, passing),
        )
        clock = iter(float(tick) for tick in range(100))
        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            with mock.patch.object(time, "perf_counter", lambda: next(clock)):
                code, value, reason = native_lifecycle.run_native_acceptance(synthetic_args(exe), plan)

        self.assertEqual((code, reason), (runtime.RunOutcome.FAIL, "CLOSE_GUARD_CARD_UIA_TIMEOUT"))
        metrics = value["metrics"]
        self.assertEqual(
            [timing["phase"] for timing in metrics["phase_timings"]],
            ["LAUNCH_WINDOW", "LAUNCH", "SAVE", "CLOSE"],
        )
        self.assertTrue(all(timing["ms"] > 0 for timing in metrics["phase_timings"]))
        self.assertEqual(
            metrics["counters"],
            {
                "editor_reads": 2,
                "copy_resends": 0,
                "clipboard_retries": 0,
                "foreground_recoveries": 0,
                "uia_queries": 1,
            },
        )
        evidence.validate_metrics(metrics)
        # Outside a goal run nothing is recorded or counted.
        self.assertIsNone(runtime._ACTIVE_METRICS.get())
        with runtime.phase("LAUNCH"):
            runtime.count("editor_reads")


class PrivacyAndCliTests(unittest.TestCase):
    def test_isolation_cleanup_retries_transient_permission_errors(self) -> None:
        root = Path("temporary-native-root")
        with (
            mock.patch.object(
                shutil,
                "rmtree",
                side_effect=[PermissionError(), PermissionError(), None],
            ) as remove,
            mock.patch.object(time, "sleep") as sleep,
        ):
            native_win32.remove_tree_with_retry(root, timeout=1.0)

        self.assertEqual(remove.call_count, 3)
        self.assertEqual(sleep.call_count, 2)

    def test_isolation_cleanup_still_fails_after_the_retry_budget(self) -> None:
        with mock.patch.object(
            shutil, "rmtree", side_effect=PermissionError()
        ):
            with self.assertRaises(PermissionError):
                native_win32.remove_tree_with_retry(Path("temporary-native-root"), timeout=0.0)

    def test_exception_sanitizer_never_returns_exception_text(self) -> None:
        secret = "UNIQUE-DOCUMENT-CONTENT"

        result = runtime.safe_exception_name(RuntimeError(secret))

        self.assertEqual(result, "RuntimeError")
        self.assertNotIn(secret, result)

    def test_failure_type_prefers_safe_detail_and_rejects_unsafe_detail(self) -> None:
        for name in ("PermissionError", "TypeError", "COMError"):
            with self.subTest(name=name):
                self.assertEqual(
                    runtime.safe_failure_type(runtime.HarnessFailure("RUNTIME_ARTIFACT_SCAN_FAILED", name)),
                    name,
                )
        for detail in ("UNIQUE_SECRET", "secret text", "secret-text"):
            with self.subTest(detail=detail):
                self.assertEqual(
                    runtime.safe_failure_type(runtime.HarnessFailure("RUNTIME_ARTIFACT_SCAN_FAILED", detail)),
                    "HarnessFailure",
                )

    def test_constructs_isolated_absolute_launch_without_starting_process(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            exe = root / "bin" / "markturbo.exe"
            target = root / "workspace" / "case.md"
            data = root / "data"
            config = root / "config"
            workspace = root / "workspace"
            stderr = root / "stderr.log"
            with mock.patch("subprocess.Popen") as popen:
                spec = native_win32.build_launch_spec(
                    exe,
                    target,
                    data,
                    config,
                    workspace,
                    stderr,
                    {
                        "OPENAI_API_KEY": "must-not-propagate",
                        "ANTHROPIC_API_KEY": "must-not-propagate",
                        "PATH": "path",
                    },
                )

            popen.assert_not_called()
            self.assertEqual(spec.args, (str(exe), str(target)))
            self.assertEqual(spec.cwd, str(workspace))
            self.assertEqual(spec.env["MARKTURBO_DATA_DIR"], str(data))
            self.assertEqual(spec.env["MARKTURBO_CONFIG_DIR"], str(config))
            self.assertEqual(spec.env["RUST_LOG"], "debug")
            self.assertNotIn("OPENAI_API_KEY", spec.env)
            self.assertNotIn("ANTHROPIC_API_KEY", spec.env)

    def test_default_failure_receipts_preserve_retained_evidence(self) -> None:
        for module in (HARNESS, goal03, goal06, goal07):
            with self.subTest(goal=module.SCHEMA), tempfile.TemporaryDirectory() as temporary:
                args = module.parse_args(["--expect-exe-sha256", HASH])
                relative = args.evidence.relative_to(evidence.REPO)
                root = Path(temporary)
                retained = root / "docs" / "evidence" / relative.name
                retained.parent.mkdir(parents=True)
                original = b'{"status": "PASS"}\n'
                retained.write_bytes(original)
                output = root / relative
                stderr = io.StringIO()
                with (
                    mock.patch.object(evidence, "REPO", root),
                    contextlib.redirect_stderr(stderr),
                ):
                    returncode = module.main(
                        ["--exe", str(root / "missing.exe"), "--expect-exe-sha256", HASH]
                    )

                self.assertEqual(returncode, 1)
                self.assertIn("FAIL: EXECUTABLE_MISSING", stderr.getvalue())
                self.assertEqual(retained.read_bytes(), original)
                self.assertEqual(json.loads(output.read_text(encoding="utf-8"))["status"], "FAIL")
                explicit = root / "chosen-receipt.json"
                self.assertEqual(
                    module.parse_args(
                        ["--expect-exe-sha256", HASH, "--evidence", str(explicit)]
                    ).evidence,
                    explicit,
                )

    def test_parser_exposes_debug_case_and_workdir_retention(self) -> None:
        case = HARNESS.REQUIRED_CASE_IDS[0]
        args = HARNESS.parse_args(
            [
                "--expect-exe-sha256",
                HASH,
                "--case",
                case,
                "--keep-workdir-on-failure",
            ]
        )
        self.assertEqual(args.case, case)
        self.assertTrue(args.keep_workdir_on_failure)

    def test_single_case_run_never_claims_acceptance_pass(self) -> None:
        class FakeHarness:
            def __init__(self, *_args):
                pass

            def scenario_lifecycle_session(self):
                return {}

            def cleanup(self):
                pass

        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            expected = hashlib.sha256(exe.read_bytes()).hexdigest()
            args = HARNESS.parse_args(
                [
                    "--exe",
                    str(exe),
                    "--expect-exe-sha256",
                    expected,
                    "--case",
                    HARNESS.REQUIRED_CASE_IDS[0],
                ]
            )
            with mock.patch.dict(
                HARNESS.__dict__,
                {
                    "preflight": lambda *_args: (object(), object()),
                    "load_pywinauto": lambda: (object(), object(), object(), object(), object()),
                    "Goal02Harness": FakeHarness,
                },
            ):
                returncode, evidence, code = native_lifecycle.run_native_acceptance(
                    args, HARNESS.native_run_plan()
                )

        self.assertEqual((returncode, evidence["status"], code), (runtime.RunOutcome.FAIL, "FAIL", "PARTIAL_CASE_RUN"))
        self.assertEqual(evidence["cases"][0]["status"], "PASS")
        self.assertTrue(all(case["status"] == "NOT_RUN" for case in evidence["cases"][1:]))

    def test_run_lifecycle_cleans_success_and_keeps_failure_or_partial_workdirs(self) -> None:
        roots: list[Path] = []

        class FakeHarness:
            def __init__(self, _exe, root, *_args):
                roots.append(root)

            def scenario_lifecycle_session(self):
                return {}

            def cleanup(self):
                pass

        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            expected = hashlib.sha256(exe.read_bytes()).hexdigest()
            patch_run = {
                "preflight": lambda *_args: (object(), object()),
                "load_pywinauto": lambda: (object(), object(), object(), object(), object()),
                "Goal02Harness": FakeHarness,
            }

            with mock.patch.dict(HARNESS.__dict__, patch_run):
                success_args = HARNESS.parse_args(["--exe", str(exe), "--expect-exe-sha256", expected])
                success_code, _, _ = native_lifecycle.run_native_acceptance(
                    success_args, HARNESS.native_run_plan()
                )

                partial_args = HARNESS.parse_args(
                    [
                        "--exe",
                        str(exe),
                        "--expect-exe-sha256",
                        expected,
                        "--case",
                        HARNESS.REQUIRED_CASE_IDS[0],
                        "--keep-workdir-on-failure",
                    ]
                )
                partial_code, _, partial_reason = native_lifecycle.run_native_acceptance(
                    partial_args, HARNESS.native_run_plan()
                )

            self.assertEqual(success_code, 0)
            self.assertFalse(roots[0].exists())
            self.assertEqual((partial_code, partial_reason), (1, "PARTIAL_CASE_RUN"))
            self.assertIsNotNone(partial_args.debug_workdir)
            self.assertTrue(partial_args.debug_workdir.exists())
            shutil.rmtree(partial_args.debug_workdir)

        roots.clear()

        class FailingHarness(FakeHarness):
            def scenario_lifecycle_session(self):
                raise runtime.HarnessFailure("TEST_CASE_FAILURE")

        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            expected = hashlib.sha256(exe.read_bytes()).hexdigest()
            args = HARNESS.parse_args(
                [
                    "--exe",
                    str(exe),
                    "--expect-exe-sha256",
                    expected,
                    "--keep-workdir-on-failure",
                ]
            )
            with mock.patch.dict(
                HARNESS.__dict__,
                {
                    "preflight": lambda *_args: (object(), object()),
                    "load_pywinauto": lambda: (object(), object(), object(), object(), object()),
                    "Goal02Harness": FailingHarness,
                },
            ):
                returncode, _, code = native_lifecycle.run_native_acceptance(
                    args, HARNESS.native_run_plan()
                )

            self.assertEqual((returncode, code), (runtime.RunOutcome.FAIL, "TEST_CASE_FAILURE"))
            self.assertIsNotNone(args.debug_workdir)
            self.assertTrue(args.debug_workdir.exists())
            shutil.rmtree(args.debug_workdir)

    def test_isolation_copy_failure_is_fail_closed_and_keeps_requested_workdir(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            expected = hashlib.sha256(exe.read_bytes()).hexdigest()
            args = HARNESS.parse_args(
                [
                    "--exe",
                    str(exe),
                    "--expect-exe-sha256",
                    expected,
                    "--keep-workdir-on-failure",
                ]
            )
            with (
                mock.patch.dict(
                    HARNESS.__dict__,
                    {
                        "preflight": lambda *_args: (object(), object()),
                        "load_pywinauto": lambda: (object(), object(), object(), object(), object()),
                    },
                ),
                mock.patch.object(shutil, "copy2", side_effect=OSError("denied")),
            ):
                returncode, evidence, code = native_lifecycle.run_native_acceptance(
                    args, HARNESS.native_run_plan()
                )

            self.assertEqual((returncode, evidence["status"], code), (runtime.RunOutcome.FAIL, "FAIL", "ISOLATION_COPY_FAILED"))
            self.assertTrue(all(case["status"] == "NOT_RUN" for case in evidence["cases"]))
            self.assertIsNotNone(args.debug_workdir)
            self.assertTrue(args.debug_workdir.exists())
            shutil.rmtree(args.debug_workdir)

    def test_isolation_copy_failure_persists_fail_closed_evidence(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = root / "markturbo.exe"
            evidence_path = root / "evidence.json"
            exe.write_bytes(b"test executable")
            expected = hashlib.sha256(exe.read_bytes()).hexdigest()
            with (
                mock.patch.dict(
                    HARNESS.__dict__,
                    {
                        "preflight": lambda *_args: (object(), object()),
                        "load_pywinauto": lambda: (object(), object(), object(), object(), object()),
                    },
                ),
                mock.patch.object(shutil, "copy2", side_effect=OSError("denied")),
            ):
                with contextlib.redirect_stderr(io.StringIO()):
                    returncode = HARNESS.main(
                        [
                            "--exe",
                            str(exe),
                            "--expect-exe-sha256",
                            expected,
                            "--evidence",
                            str(evidence_path),
                        ]
                    )

            evidence = json.loads(evidence_path.read_text(encoding="utf-8"))
            self.assertEqual(returncode, 1)
            self.assertEqual(evidence["status"], "FAIL")
            self.assertTrue(all(case["status"] == "NOT_RUN" for case in evidence["cases"]))


SYNTHETIC_CASES = ("first", "second", "third")
SYNTHETIC_CONTRACT = evidence.EvidenceContract(
    schema="markturbo.synthetic-native-acceptance",
    case_flows={case: case for case in SYNTHETIC_CASES},
    observation_keys=frozenset(),
    fingerprint_keys=frozenset(),
    required_observations={case: frozenset() for case in SYNTHETIC_CASES},
    validate_runtime_scan=lambda _value: None,
    validate_passed_case=lambda _case, _observations: None,
    private_sentinels=("UNIQUE-DOCUMENT-CONTENT",),
)


class SyntheticHarness:
    def __init__(self, _exe, root, *_args) -> None:
        self.root = root

    def cleanup(self) -> None:
        pass


def synthetic_plan(
    outcomes: tuple[object, ...], preflight: object | None = None
) -> native_lifecycle.NativeRunPlan:
    """A plan whose cases pass ({}), FAIL or BLOCK (an exception to raise)."""

    def scenario(outcome: object):
        def run() -> dict:
            if isinstance(outcome, BaseException):
                raise outcome
            return {}

        return run

    return native_lifecycle.NativeRunPlan(
        required_case_ids=SYNTHETIC_CASES,
        workdir_prefix="markturbo-synthetic-native-",
        new_evidence=lambda expected: evidence.new_evidence(SYNTHETIC_CONTRACT, expected),
        # The envelope validator is tested on its own; these runs bind no real executable.
        validate_evidence=lambda _value: None,
        preflight=preflight or (lambda *_args: (object(), object())),
        ui_types_loader=lambda: (),
        harness_factory=SyntheticHarness,
        scenarios=lambda _harness: tuple(scenario(outcome) for outcome in outcomes),
    )


def synthetic_args(exe: Path, evidence_path: Path | None = None, **extra: object) -> argparse.Namespace:
    return argparse.Namespace(
        exe=exe,
        expect_exe_sha256=hashlib.sha256(exe.read_bytes()).hexdigest(),
        evidence=evidence_path,
        ui_timeout=1.0,
        case=None,
        keep_workdir_on_failure=False,
        keep_going=False,
        **extra,
    )


class KeepGoingTests(unittest.TestCase):
    def run_cases(
        self, outcomes: tuple[object, ...], keep_going: bool
    ) -> tuple[runtime.RunOutcome, dict, str]:
        with tempfile.TemporaryDirectory() as temporary:
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            args = synthetic_args(exe)
            args.keep_going = keep_going
            return native_lifecycle.run_native_acceptance(args, synthetic_plan(outcomes))

    def statuses(self, value: dict) -> list[tuple[str, str | None]]:
        return [(case["status"], case["reason_code"]) for case in value["cases"]]

    def test_a_failure_stops_the_later_cases_by_default(self) -> None:
        code, value, reason = self.run_cases(
            (runtime.HarnessFailure("FIRST_FAILED"), {}, {}), keep_going=False
        )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.FAIL, "FAIL", "FIRST_FAILED"))
        self.assertEqual(
            self.statuses(value),
            [
                ("FAIL", "FIRST_FAILED"),
                ("NOT_RUN", "SKIPPED_AFTER_FAILURE"),
                ("NOT_RUN", "SKIPPED_AFTER_FAILURE"),
            ],
        )

    def test_keep_going_runs_every_case_and_the_first_failure_decides(self) -> None:
        code, value, reason = self.run_cases(
            (runtime.HarnessFailure("FIRST_FAILED"), {}, RuntimeError("UNIQUE-DOCUMENT-CONTENT")),
            keep_going=True,
        )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.FAIL, "FAIL", "FIRST_FAILED"))
        self.assertEqual(
            self.statuses(value),
            [("FAIL", "FIRST_FAILED"), ("PASS", None), ("FAIL", "INTERNAL_FAILURE")],
        )

    def test_keep_going_still_stops_at_blocked(self) -> None:
        code, value, reason = self.run_cases(
            (runtime.HarnessFailure("FIRST_FAILED"), runtime.HarnessBlocked("SESSION_NOT_ACTIVE"), {}),
            keep_going=True,
        )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.FAIL, "FAIL", "FIRST_FAILED"))
        self.assertEqual(
            self.statuses(value),
            [
                ("FAIL", "FIRST_FAILED"),
                ("BLOCKED", "SESSION_NOT_ACTIVE"),
                ("BLOCKED", "SKIPPED_AFTER_BLOCKED"),
            ],
        )

    def test_keep_going_passes_only_when_every_case_passes(self) -> None:
        code, value, reason = self.run_cases(({}, {}, {}), keep_going=True)

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.PASS, "PASS", "ALL_REQUIRED_CASES"))

    def test_fail_outranks_blocked_and_pass(self) -> None:
        self.assertEqual(
            runtime.RunOutcome.worst(runtime.RunOutcome.PASS, runtime.RunOutcome.BLOCKED),
            runtime.RunOutcome.BLOCKED,
        )
        self.assertEqual(
            runtime.RunOutcome.worst(
                runtime.RunOutcome.BLOCKED, runtime.RunOutcome.FAIL, runtime.RunOutcome.PASS
            ),
            runtime.RunOutcome.FAIL,
        )
        self.assertEqual(
            runtime.RunOutcome.worst(runtime.RunOutcome.PASS, runtime.RunOutcome.PASS),
            runtime.RunOutcome.PASS,
        )




if __name__ == "__main__":
    unittest.main()
