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

from scripts.markturbo_tools.native import (
    evidence,
    goal03,
    goal06,
    goal07,
    lifecycle as native_lifecycle,
    runtime,
    win32 as native_win32,
)
from scripts.markturbo_tools.native import goal02 as HARNESS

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


class SessionFake:
    """The real preflight's boundaries: hash + environment, Win32, clipboard."""

    def __init__(self, clipboard: str | None = "user clipboard", restore_fails: bool = False) -> None:
        self.events: list[object] = []
        self.clipboard = clipboard
        self.restore_fails = restore_fails
        self.sequence = 11
        self._restoring = False
        fake = self

        class Win32:
            def keep_display_awake(self) -> None:
                fake.events.append("awake")

            def allow_display_sleep(self) -> None:
                fake.events.append("sleep")

        self.win32 = Win32()

    def preflight(self, exe: Path, expected: str, scratch: dict, _fingerprint=None):
        self.events.append("preflight")
        scratch["executable"].update(sha256=expected, hash_verified=True)
        scratch["environment"] = {"input_desktop": "Default"}
        return self.win32, runtime.SecurityContext(1, 0x2000, "medium")

    def read(self, timeout: float | None = None) -> str | None:
        if not self._restoring:
            self.events.append("save-clipboard")
        return self.clipboard

    def write(self, value: str | None, timeout: float | None = None) -> None:
        self.events.append(("restore-clipboard", value))
        if self.restore_fails:
            raise runtime.HarnessBlocked("CLIPBOARD_UNAVAILABLE")
        self._restoring = True
        self.clipboard = value
        self.sequence += 1

    def patches(self) -> contextlib.ExitStack:
        stack = contextlib.ExitStack()
        stack.enter_context(mock.patch.object(native_lifecycle, "_preflight", self.preflight))
        stack.enter_context(mock.patch.object(native_lifecycle, "read_clipboard_text", self.read))
        stack.enter_context(mock.patch.object(native_lifecycle, "write_clipboard_text", self.write))
        stack.enter_context(
            mock.patch.object(native_lifecycle, "clipboard_sequence_number", lambda: self.sequence)
        )
        real_win_dll = getattr(native_win32.ctypes, "WinDLL", None)

        def guarded_win_dll(name: str, *args: object, **kwargs: object):
            if name == "user32":
                raise AssertionError("the session fake reached the real user32")
            if real_win_dll is None:
                raise AssertionError(f"WinDLL is unavailable for {name}")
            return real_win_dll(name, *args, **kwargs)

        stack.enter_context(
            mock.patch.object(native_win32.ctypes, "WinDLL", guarded_win_dll, create=True)
        )
        return stack


class NativeSessionTests(unittest.TestCase):
    def test_a_single_goal_run_saves_and_restores_the_clipboard_once(self) -> None:
        fake = SessionFake()
        observed: list[object] = []

        def scenario_events() -> dict:
            observed.append(list(fake.events))
            return {}

        plan = synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight)
        plan = dataclasses.replace(
            plan, scenarios=lambda _harness: (scenario_events,) * len(SYNTHETIC_CASES)
        )
        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            code, value, reason = native_lifecycle.run_native_acceptance(synthetic_args(exe), plan)

        self.assertEqual((code, reason), (runtime.RunOutcome.PASS, "ALL_REQUIRED_CASES"))
        self.assertEqual(observed[0], ["preflight", "awake", "save-clipboard"])
        self.assertEqual(
            fake.events,
            ["preflight", "awake", "save-clipboard", ("restore-clipboard", "user clipboard"), "sleep"],
        )
        self.assertEqual(value["environment"], {"input_desktop": "Default"})
        self.assertIsNone(native_lifecycle._ACTIVE_SESSION.get())

    def test_a_clipboard_that_cannot_be_restored_fails_the_run(self) -> None:
        fake = SessionFake(restore_fails=True)
        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            code, value, reason = native_lifecycle.run_native_acceptance(
                synthetic_args(exe), synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight)
            )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.FAIL, "FAIL", "CLIPBOARD_RESTORE_FAILED"))
        self.assertEqual(value["cases"][-1]["reason_code"], "CLIPBOARD_RESTORE_FAILED")
        self.assertIn("sleep", fake.events)

    def test_a_relay_that_replaces_the_restore_fails_the_run(self) -> None:
        class RelaysTheRestore(SessionFake):
            def __init__(self) -> None:
                super().__init__()
                self.relaying = False

            def write(self, value: str | None, timeout: float | None = None) -> None:
                super().write(value)
                self.relaying = True

            def read(self, timeout: float | None = None) -> str | None:
                return "relay content" if self.relaying else self.clipboard

        fake = RelaysTheRestore()
        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            code, value, reason = native_lifecycle.run_native_acceptance(
                synthetic_args(exe), synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight)
            )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.FAIL, "FAIL", "CLIPBOARD_RESTORE_FAILED"))
        self.assertEqual(value["cases"][-1]["reason_code"], "CLIPBOARD_RESTORE_FAILED")

    def test_a_relay_that_replaces_the_restore_once_is_rewritten(self) -> None:
        class RelaysOnce(SessionFake):
            def __init__(self) -> None:
                super().__init__()
                self.replacements = 1

            def read(self, timeout: float | None = None) -> str | None:
                if getattr(self, "_restoring", False) and self.replacements:
                    self.replacements -= 1
                    self.clipboard = "relay content"
                return self.clipboard

        fake = RelaysOnce()
        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            code, value, reason = native_lifecycle.run_native_acceptance(
                synthetic_args(exe), synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight)
            )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.PASS, "PASS", "ALL_REQUIRED_CASES"))
        self.assertEqual(fake.clipboard, "user clipboard")
        self.assertEqual(
            [event for event in fake.events if isinstance(event, tuple)],
            [("restore-clipboard", "user clipboard")] * 2,
        )

    def test_the_session_fake_guard_fails_a_test_that_reaches_user32(self) -> None:
        fake = SessionFake()

        with mock.patch.object(native_win32._ClipboardApi, "_instance", None):
            with fake.patches():
                with self.assertRaises(AssertionError):
                    native_win32.clipboard_sequence_number()

    def test_a_non_text_clipboard_blocks_before_any_case(self) -> None:
        fake = SessionFake()

        def non_text(timeout: float | None = None) -> str | None:
            raise runtime.HarnessBlocked("CLIPBOARD_CONTAINS_NON_TEXT")

        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            with mock.patch.object(native_lifecycle, "read_clipboard_text", non_text):
                code, value, reason = native_lifecycle.run_native_acceptance(
                    synthetic_args(exe), synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight)
                )

        self.assertEqual((code, value["status"], reason), (runtime.RunOutcome.BLOCKED, "BLOCKED", "CLIPBOARD_CONTAINS_NON_TEXT"))
        # Nothing was saved, so nothing is written back; the display is released.
        self.assertEqual(fake.events, ["preflight", "awake", "sleep"])

    def test_the_session_save_retries_an_empty_clipboard_read(self) -> None:
        fake = SessionFake()
        reads = iter([None, "user clipboard"])

        def transient(timeout: float | None = None) -> str | None:
            if getattr(fake, "_restoring", False):
                return fake.clipboard
            fake.events.append("save-clipboard")
            return next(reads)

        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            with mock.patch.object(native_lifecycle, "read_clipboard_text", transient):
                code, _value, reason = native_lifecycle.run_native_acceptance(
                    synthetic_args(exe),
                    synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight),
                )

        self.assertEqual((code, reason), (runtime.RunOutcome.PASS, "ALL_REQUIRED_CASES"))
        self.assertEqual(fake.events.count("save-clipboard"), 2)
        self.assertIn(("restore-clipboard", "user clipboard"), fake.events)

    def test_a_snapshot_that_never_settles_blocks_before_any_case(self) -> None:
        fake = SessionFake()
        moves = itertools.count()

        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            with (
                mock.patch.object(
                    native_lifecycle, "clipboard_sequence_number", lambda: next(moves)
                ),
                mock.patch.object(native_win32, "CLIPBOARD_SETTLE_SECONDS", 0.005),
                mock.patch.object(native_win32, "CLIPBOARD_SETTLE_TIMEOUT_SECONDS", 0.01),
                mock.patch.object(native_win32, "CLIPBOARD_SETTLE_POLL_SECONDS", 0.002),
                mock.patch.object(native_win32, "CLIPBOARD_VERIFY_TIMEOUT_SECONDS", 0.05),
            ):
                code, value, reason = native_lifecycle.run_native_acceptance(
                    synthetic_args(exe),
                    synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight),
                )

        self.assertEqual(
            (code, value["status"], reason), (runtime.RunOutcome.BLOCKED, "BLOCKED", "CLIPBOARD_SNAPSHOT_UNKNOWN")
        )
        self.assertEqual(value["cases"][0]["reason_code"], "CLIPBOARD_SNAPSHOT_UNKNOWN")
        self.assertEqual(fake.events, ["preflight", "awake", "sleep"])
        self.assertEqual(fake.clipboard, "user clipboard")

    def test_a_transiently_empty_save_that_then_never_settles_blocks_before_any_case(self) -> None:
        fake = SessionFake()
        moves = itertools.count(1)
        moved = [False]

        def sequence() -> int:
            if getattr(fake, "_restoring", False):
                return fake.sequence
            return next(moves) if moved[0] else 5

        def transient(timeout: float | None = None) -> str | None:
            if getattr(fake, "_restoring", False):
                return fake.clipboard
            fake.events.append("save-clipboard")
            moved[0] = True
            return None

        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            exe = Path(temporary) / "markturbo.exe"
            exe.write_bytes(b"test executable")
            with (
                mock.patch.object(native_lifecycle, "read_clipboard_text", transient),
                mock.patch.object(native_lifecycle, "clipboard_sequence_number", sequence),
                mock.patch.object(native_win32, "CLIPBOARD_SETTLE_SECONDS", 0.005),
                mock.patch.object(native_win32, "CLIPBOARD_SETTLE_TIMEOUT_SECONDS", 0.01),
                mock.patch.object(native_win32, "CLIPBOARD_SETTLE_POLL_SECONDS", 0.002),
                mock.patch.object(native_win32, "CLIPBOARD_VERIFY_TIMEOUT_SECONDS", 0.05),
            ):
                code, value, reason = native_lifecycle.run_native_acceptance(
                    synthetic_args(exe),
                    synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight),
                )

        self.assertEqual(
            (code, value["status"], reason), (runtime.RunOutcome.BLOCKED, "BLOCKED", "CLIPBOARD_SNAPSHOT_UNKNOWN")
        )
        self.assertEqual(value["cases"][0]["reason_code"], "CLIPBOARD_SNAPSHOT_UNKNOWN")
        self.assertEqual(fake.events, ["preflight", "awake", "save-clipboard", "sleep"])
        self.assertEqual(fake.clipboard, "user clipboard")

    def test_a_suite_preflights_copies_and_saves_the_clipboard_once(self) -> None:
        fake = SessionFake()
        copies: list[Path] = []
        real_copy = shutil.copy2

        def copy2(source, target):
            copies.append(Path(target))
            return real_copy(source, target)

        with tempfile.TemporaryDirectory() as temporary, fake.patches():
            root = Path(temporary)
            exe = root / "markturbo.exe"
            exe.write_bytes(b"test executable")
            runs = [
                (
                    name,
                    synthetic_args(exe, root / f"{name}.json"),
                    synthetic_plan(({}, {}, {}), preflight=native_lifecycle.preflight),
                )
                for name in ("goal-a", "goal-b")
            ]
            stdout, stderr = io.StringIO(), io.StringIO()
            with (
                mock.patch.object(shutil, "copy2", copy2),
                contextlib.redirect_stdout(stdout),
                contextlib.redirect_stderr(stderr),
            ):
                code = native_lifecycle.main_native_acceptance_suite(runs, keep_going=False)

            values = [json.loads((root / f"{name}.json").read_text("utf-8")) for name in ("goal-a", "goal-b")]
            self.assertFalse(copies[0].parent.exists())

        self.assertEqual(code, 0)
        self.assertEqual(
            fake.events,
            ["preflight", "awake", "save-clipboard", ("restore-clipboard", "user clipboard"), "sleep"],
        )
        self.assertEqual(len(copies), 1)
        for value in values:
            self.assertEqual(value["status"], "PASS")
            self.assertTrue(value["executable"]["copy_hash_verified"])
        self.assertIn("overall: PASS", stdout.getvalue())

    def run_suite(
        self, first: tuple[object, ...], keep_going: bool, first_harness: type = SyntheticHarness
    ) -> tuple[int, list[dict]]:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = root / "markturbo.exe"
            exe.write_bytes(b"test executable")
            first_plan = dataclasses.replace(synthetic_plan(first), harness_factory=first_harness)
            runs = [
                ("goal-a", synthetic_args(exe, root / "a.json"), first_plan),
                ("goal-b", synthetic_args(exe, root / "b.json"), synthetic_plan(({}, {}, {}))),
            ]
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = native_lifecycle.main_native_acceptance_suite(runs, keep_going=keep_going)
            return code, [json.loads((root / name).read_text("utf-8")) for name in ("a.json", "b.json")]

    def test_a_suite_stops_after_a_failed_goal_unless_keep_going(self) -> None:
        failing = (runtime.HarnessFailure("FIRST_FAILED"), {}, {})

        code, (first, second) = self.run_suite(failing, keep_going=False)
        self.assertEqual((code, first["status"], second["status"]), (1, "FAIL", "FAIL"))
        self.assertEqual(
            {case["reason_code"] for case in second["cases"]}, {"SKIPPED_AFTER_FAILURE"}
        )
        self.assertEqual(second["summary"]["not_run_case_count"], len(SYNTHETIC_CASES))

        code, (first, second) = self.run_suite(failing, keep_going=True)
        self.assertEqual((code, first["status"], second["status"]), (1, "FAIL", "PASS"))
        self.assertEqual(first["cases"][1]["status"], "PASS")

    def test_a_suite_always_stops_after_a_goal_cleanup_failure(self) -> None:
        class CleanupFails(SyntheticHarness):
            def cleanup(self) -> None:
                shutil.rmtree(self.root)  # keep the test's temp space clean
                raise runtime.HarnessFailure("PROCESS_CLEANUP_FAILED")

        code, (first, second) = self.run_suite(
            ({}, {}, {}), keep_going=True, first_harness=CleanupFails
        )

        self.assertEqual((code, first["status"], second["status"]), (1, "FAIL", "FAIL"))
        self.assertEqual(
            {case["reason_code"] for case in second["cases"]}, {"SKIPPED_AFTER_CLEANUP_FAILURE"}
        )
        self.assertEqual(second["summary"]["not_run_case_count"], len(SYNTHETIC_CASES))

    def test_a_suite_always_stops_after_a_blocked_goal(self) -> None:
        code, (first, second) = self.run_suite(
            (runtime.HarnessBlocked("SESSION_NOT_ACTIVE"), {}, {}), keep_going=True
        )

        self.assertEqual((code, first["status"], second["status"]), (2, "BLOCKED", "BLOCKED"))
        self.assertEqual(
            {case["reason_code"] for case in second["cases"]}, {"SKIPPED_AFTER_BLOCKED"}
        )

    def test_a_suite_folds_a_skipped_goals_evidence_write_failure_into_the_outcome(self) -> None:
        # A write failure while a stopped goal still persists its evidence is a
        # behavioural FAIL, so it decides the exit status like any other goal.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = root / "markturbo.exe"
            exe.write_bytes(b"test executable")
            runs = [
                (
                    "goal-a",
                    synthetic_args(exe, root / "a.json"),
                    synthetic_plan((runtime.HarnessBlocked("SESSION_NOT_ACTIVE"), {}, {})),
                ),
                ("goal-b", synthetic_args(exe, root / "b.json"), synthetic_plan(({}, {}, {}))),
            ]
            write_evidence = native_lifecycle.write_evidence

            def refuse_the_skipped_evidence(path, *args, **kwargs):
                if Path(path) == root / "b.json":
                    raise OSError("denied")
                return write_evidence(path, *args, **kwargs)

            stderr = io.StringIO()
            with (
                mock.patch.object(native_lifecycle, "write_evidence", refuse_the_skipped_evidence),
                contextlib.redirect_stdout(io.StringIO()),
                contextlib.redirect_stderr(stderr),
            ):
                code = native_lifecycle.main_native_acceptance_suite(runs, keep_going=False)

            first = json.loads((root / "a.json").read_text("utf-8"))
            self.assertFalse((root / "b.json").exists())

        self.assertEqual(code, 1)
        self.assertEqual(first["status"], "BLOCKED")
        self.assertIn("FAIL: EVIDENCE_WRITE_FAILED", stderr.getvalue())
        self.assertIn("overall: FAIL", stderr.getvalue())

    def test_the_suite_combines_goal_outcomes_worst_first(self) -> None:
        def statuses_and_reasons(root: Path, names: tuple[str, ...]) -> list[tuple[str, str]]:
            recorded = [
                json.loads((root / f"{name}.json").read_text("utf-8")) for name in names
            ]
            return [
                (value["status"], value["cases"][0]["reason_code"]) for value in recorded
            ]

        # PASS then FAIL then PASS: the running order is worst-first, so the
        # middle goal's FAIL decides even though the last goal ran and passed.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = root / "markturbo.exe"
            exe.write_bytes(b"test executable")
            runs = [
                ("goal-a", synthetic_args(exe, root / "a.json"), synthetic_plan(({}, {}, {}))),
                (
                    "goal-b",
                    synthetic_args(exe, root / "b.json"),
                    synthetic_plan((runtime.HarnessFailure("FIRST_FAILED"), {}, {})),
                ),
                (
                    "goal-c",
                    synthetic_args(exe, root / "c.json"),
                    synthetic_plan(({}, {}, {})),
                ),
            ]
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = native_lifecycle.main_native_acceptance_suite(runs, keep_going=True)
            observed = statuses_and_reasons(root, ("a", "b", "c"))

        self.assertEqual(code, 1)
        self.assertEqual(
            observed,
            [("PASS", None), ("FAIL", "FIRST_FAILED"), ("PASS", None)],
        )

        # FAIL then PASS without keep_going: the later goal never runs, so its
        # evidence carries SKIPPED_AFTER_FAILURE.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = root / "markturbo.exe"
            exe.write_bytes(b"test executable")
            runs = [
                (
                    "goal-a",
                    synthetic_args(exe, root / "a.json"),
                    synthetic_plan((runtime.HarnessFailure("FIRST_FAILED"), {}, {})),
                ),
                ("goal-b", synthetic_args(exe, root / "b.json"), synthetic_plan(({}, {}, {}))),
            ]
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = native_lifecycle.main_native_acceptance_suite(runs, keep_going=False)
            observed = statuses_and_reasons(root, ("a", "b"))

        self.assertEqual(code, 1)
        self.assertEqual(observed, [("FAIL", "FIRST_FAILED"), ("FAIL", "SKIPPED_AFTER_FAILURE")])

        # BLOCKED then PASS with keep_going: a goal block stops the later
        # goals, so the stop's BLOCKED decides the run.
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            exe = root / "markturbo.exe"
            exe.write_bytes(b"test executable")
            runs = [
                (
                    "goal-a",
                    synthetic_args(exe, root / "a.json"),
                    synthetic_plan((runtime.HarnessBlocked("SESSION_NOT_ACTIVE"), {}, {})),
                ),
                ("goal-b", synthetic_args(exe, root / "b.json"), synthetic_plan(({}, {}, {}))),
            ]
            with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
                code = native_lifecycle.main_native_acceptance_suite(runs, keep_going=True)
            observed = statuses_and_reasons(root, ("a", "b"))

        self.assertEqual(code, 2)
        self.assertEqual(
            observed,
            [
                ("BLOCKED", "SESSION_NOT_ACTIVE"),
                ("BLOCKED", "SKIPPED_AFTER_BLOCKED"),
            ],
        )
