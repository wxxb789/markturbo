"""Synthetic tests for probe geometry and measurement contracts."""

from __future__ import annotations

import argparse
import json
import subprocess
import tempfile
import unittest
from datetime import UTC, datetime, timedelta
from pathlib import Path
from unittest import mock

from scripts.markturbo_tools import goal04, metrics, probe

from .probe_fixtures import (
    fixture_build_evidence,
    fixture_host_context,
    fixture_quiet_evidence,
    fixture_source_state,
    fixture_startup_sample,
)

RECT = probe.RECT
EXPECTED_CHILD_FAILURES = probe.expected_child_failures
DURATION_US = probe.duration_us
PERCENTILE = metrics.nearest_rank_percentile
QUIET_GATE_FAILURES = probe.quiet_gate_failures


class NativeChromeGeometryTests(unittest.TestCase):
    def setUp(self) -> None:
        self.client = RECT(100, 200, 1300, 1000)

    def failures(self, child, require_insets: bool):
        return EXPECTED_CHILD_FAILURES(
            [(1, "WRY_WEBVIEW", child, True)],
            ["WRY_WEBVIEW"],
            self.client,
            require_insets,
        )

    def test_full_client_child_only_fails_opt_in_chrome_contract(self) -> None:
        child = RECT(100, 200, 1300, 1000)

        self.assertEqual(self.failures(child, False), [])
        self.assertRegex(
            self.failures(child, True)[0],
            r"top=0,bottom=0",
        )

    def test_positive_top_and_bottom_insets_pass(self) -> None:
        child = RECT(100, 272, 1300, 972)

        self.assertEqual(self.failures(child, True), [])


class QuietGateTests(unittest.TestCase):
    def test_nearest_rank_percentile_matches_the_gate_contract(self) -> None:
        self.assertEqual(PERCENTILE([1, 2, 3, 4, 100], 0.95), 100)

    def test_quiet_gate_reports_only_exceeded_limits(self) -> None:
        failures = QUIET_GATE_FAILURES(
            [2.0, 4.0, 6.0],
            [0.5, 1.0, 3.0],
            5.0,
            10.0,
            2.0,
            2.0,
        )

        self.assertEqual(failures, ["disk p95 3.00% > 2.00%"])

    def test_rust_duration_units_are_normalized_to_microseconds(self) -> None:
        self.assertEqual(DURATION_US("first 8.6ms  subsequent 1.4ms"), 8600.0)
        self.assertEqual(DURATION_US("first 750µs  subsequent 200µs"), 750.0)


class FormulaProbeTests(unittest.TestCase):
    @staticmethod
    def completed_probe() -> mock.Mock:
        return mock.Mock(
            returncode=0,
            stdout="first 1ms  subsequent 250us",
            stderr="",
        )

    def test_default_formula_probe_clears_an_ambient_font_override(self) -> None:
        with (
            mock.patch.dict(probe.os.environ, {"MT_MATH_FONT_DIR": "ambient"}),
            mock.patch.object(
                probe.subprocess,
                "run",
                return_value=self.completed_probe(),
            ) as run,
        ):
            self.assertEqual(probe.formula_once(Path("test.exe"), None, 5.0), 1000.0)

        self.assertNotIn("MT_MATH_FONT_DIR", run.call_args.kwargs["env"])

    def test_formula_probe_sets_only_an_explicit_font_override(self) -> None:
        override = Path("override-fonts")
        with mock.patch.object(
            probe.subprocess,
            "run",
            return_value=self.completed_probe(),
        ) as run:
            probe.formula_once(Path("test.exe"), override, 5.0)

        self.assertEqual(run.call_args.kwargs["env"]["MT_MATH_FONT_DIR"], str(override))


class StartupTraceTests(unittest.TestCase):
    @staticmethod
    def trace(*rows: dict[str, object]) -> str:
        return "\n".join(json.dumps(row) for row in rows) + "\n"

    @staticmethod
    def event(name: str, counter: int, *, detail: str | None = None) -> dict[str, object]:
        row: dict[str, object] = {
            "schema": "markturbo-startup-v1",
            "nonce": "run-1",
            "pid": 42,
            "event": name,
            "counter": counter,
            "frequency": 1_000,
        }
        if detail is not None:
            row["detail"] = detail
        return row

    def test_parses_complete_ordered_content_free_trace(self) -> None:
        events = probe.parse_startup_trace(
            self.trace(
                self.event("process_started", 1_010),
                self.event("initial_state_ready", 1_020, detail="welcome"),
                self.event("first_frame_painted", 1_040),
                self.event("first_input_handled", 1_070),
            ),
            nonce="run-1",
            pid=42,
            frequency=1_000,
        )

        self.assertEqual(
            probe.trace_milestones(events, start_counter=1_000, frequency=1_000),
            {
                "process_started_ms": 10.0,
                "initial_state_ready_ms": 20.0,
                "first_frame_painted_ms": 40.0,
                "first_input_handled_ms": 70.0,
            },
        )
        self.assertEqual(events["initial_state_ready"].detail, "welcome")

    def test_rejects_duplicate_missing_or_foreign_events(self) -> None:
        duplicate = self.trace(
            self.event("process_started", 1),
            self.event("process_started", 2),
        )
        with self.assertRaisesRegex(ValueError, "duplicate startup event"):
            probe.parse_startup_trace(
                duplicate, nonce="run-1", pid=42, frequency=1_000
            )

        foreign = self.event("process_started", 1)
        foreign["nonce"] = "other"
        with self.assertRaisesRegex(ValueError, "nonce"):
            probe.parse_startup_trace(
                self.trace(foreign), nonce="run-1", pid=42, frequency=1_000
            )

        incomplete = probe.parse_startup_trace(
            self.trace(self.event("process_started", 1)),
            nonce="run-1",
            pid=42,
            frequency=1_000,
        )
        with self.assertRaisesRegex(ValueError, "missing startup event"):
            probe.trace_milestones(incomplete, start_counter=0, frequency=1_000)

    def test_rejects_out_of_order_or_mismatched_counter_frequency(self) -> None:
        out_of_order = probe.parse_startup_trace(
            self.trace(
                self.event("process_started", 10),
                self.event("initial_state_ready", 30),
                self.event("first_frame_painted", 20),
                self.event("first_input_handled", 40),
            ),
            nonce="run-1",
            pid=42,
            frequency=1_000,
        )
        with self.assertRaisesRegex(ValueError, "event order"):
            probe.trace_milestones(out_of_order, start_counter=0, frequency=1_000)

        wrong_frequency = self.event("process_started", 10)
        wrong_frequency["frequency"] = 10_000
        with self.assertRaisesRegex(ValueError, "frequency"):
            probe.parse_startup_trace(
                self.trace(wrong_frequency),
                nonce="run-1",
                pid=42,
                frequency=1_000,
            )

    def test_trace_reader_keeps_partial_rows_and_only_parses_new_bytes(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "trace.jsonl"
            reader = probe.StartupTraceReader(
                path, nonce="run-1", pid=42, frequency=1_000
            )
            self.assertEqual(reader.read(), {})

            first = json.dumps(self.event("process_started", 10))
            path.write_text(first, encoding="utf-8")
            self.assertEqual(reader.read(), {})
            with path.open("a", encoding="utf-8") as stream:
                stream.write("\n" + json.dumps(self.event("initial_state_ready", 20)) + "\n")

            events = reader.read()
            reader.close()
            self.assertEqual(set(events), {"process_started", "initial_state_ready"})

    def test_evidence_command_redacts_every_path_argument(self) -> None:
        argv = [
            "Q:/repo/scripts/markturbo_tools/probe.py",
            "startup",
            "--exe",
            "private/full.exe",
            "--compare=private/no-model.exe",
            "--open",
            "secrets/brief.md",
            "--label",
            "full",
        ]
        with mock.patch.object(probe.sys, "argv", argv):
            command = probe.safe_command()

        self.assertEqual(command[0], "probe.py")
        self.assertNotIn("private", " ".join(command))
        self.assertNotIn("secrets", " ".join(command))
        self.assertIn("full", command)

    def test_safe_command_normalizes_package_main_entrypoint(self) -> None:
        argv = [
            r"C:\repo\scripts\markturbo_tools\probe\__main__.py",
            "startup",
            "--exe",
            "private/full.exe",
        ]
        with mock.patch.object(probe.sys, "argv", argv):
            command = probe.safe_command()

        self.assertEqual(command[0], "probe.py")
        self.assertEqual(command[1:], ["startup", "--exe", "<redacted-path>"])


class ProbeArgumentTests(unittest.TestCase):
    @unittest.skipUnless(probe.sys.platform == "win32", "probe requires Win32")
    def test_shared_options_keep_their_value_on_either_side_of_the_subcommand(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            executable = Path(temporary) / "markturbo.exe"
            executable.write_bytes(b"")
            for arguments in (
                ["--exe", str(executable), "startup"],
                ["startup", "--exe", str(executable)],
            ):
                with self.subTest(arguments=arguments):
                    with mock.patch.object(probe, "cmd_startup") as startup:
                        self.assertEqual(probe.main(arguments), 0)
                    self.assertEqual(startup.call_args.args[0].exe, executable)


class FrameProbeReportTests(unittest.TestCase):
    def report(self, *, presented: bool = True) -> dict[str, object]:
        windows = 20
        intervals = {"p50": 16.7, "p95": 16.8, "max": 16.9}
        return {
            "schema": probe.FRAME_PROBE_SCHEMA,
            "repeats": windows,
            "layout": "wide",
            "document": {"lines": 10_000, "view": "split"},
            "intervals": 240 if presented else 0,
            "presented": presented,
            "scenarios": [
                {
                    "scenario": name,
                    "window_ms": 200.0,
                    "windows": windows,
                    "windows_with_frames": windows if presented else 0,
                    "windows_incomplete": 0,
                    "frames": windows * 12 if presented else 0,
                    "interval_ms": intervals if presented else {
                        "p50": None, "p95": None, "max": None,
                    },
                    "first_frame_ms": {"p50": 4.0, "p95": 8.0, "max": 9.0},
                }
                for name in probe.FRAME_PROBE_SCENARIOS
            ],
        }

    def test_a_complete_report_is_usable_and_names_every_scenario(self) -> None:
        lines, usable = probe.frame_probe_summary(self.report())
        self.assertTrue(usable)
        text = "\n".join(lines)
        for name in probe.FRAME_PROBE_SCENARIOS:
            self.assertIn(name, text)
        self.assertIn("p95 16.8", text)
        self.assertIn("10000 lines, view split", text)

    def test_a_run_without_presented_frames_is_not_a_measurement(self) -> None:
        lines, usable = probe.frame_probe_summary(self.report(presented=False))
        self.assertFalse(usable)
        self.assertIn("presented False", "\n".join(lines))

    def test_a_scenario_missing_a_window_is_not_a_measurement(self) -> None:
        report = self.report()
        report["scenarios"][0]["windows_with_frames"] = 19
        _, usable = probe.frame_probe_summary(report)
        self.assertFalse(usable)

    def test_a_scenario_with_no_interval_is_not_a_measurement(self) -> None:
        # One fallback frame per window keeps `windows_with_frames` complete
        # while no interval proves a second display frame followed the first.
        report = self.report()
        report["scenarios"][2]["interval_ms"] = {"p50": None, "p95": None, "max": None}
        _, usable = probe.frame_probe_summary(report)
        self.assertFalse(usable)

    def test_an_incomplete_window_is_not_a_measurement(self) -> None:
        # A window closed by the driver's deadline has no trailing observation;
        # its closing frame's cost is missing, so it must not be accepted.
        report = self.report()
        report["scenarios"][4]["windows_incomplete"] = 1
        _, usable = probe.frame_probe_summary(report)
        self.assertFalse(usable)

    def test_a_foreign_identity_or_document_is_not_a_measurement(self) -> None:
        for mutate in (
            lambda report: report.update(repeats=0),
            lambda report: report.update(repeats=1),
            lambda report: report["document"].update(view="preview"),
            lambda report: report["document"].update(lines=1000),
        ):
            report = self.report()
            mutate(report)
            _, usable = probe.frame_probe_summary(report)
            self.assertFalse(usable)

    def test_a_non_finite_measurement_is_not_a_measurement(self) -> None:
        for value in (float("nan"), float("inf")):
            report = self.report()
            report["scenarios"][0]["interval_ms"]["p95"] = value
            _, usable = probe.frame_probe_summary(report)
            self.assertFalse(usable)

    def test_a_blocked_or_other_schema_report_is_not_a_measurement(self) -> None:
        lines, usable = probe.frame_probe_summary(
            {"schema": probe.FRAME_PROBE_SCHEMA, "repeats": 20, "blocked": "no_document"}
        )
        self.assertFalse(usable)
        self.assertIn("BLOCKED: no_document", "\n".join(lines))
        report = self.report()
        report["schema"] = "markturbo-frame-probe/0"
        _, usable = probe.frame_probe_summary(report)
        self.assertFalse(usable)


class FrameProbeCompositionTests(unittest.TestCase):
    def test_a_presenting_desktop_passes(self) -> None:
        for median_ms in (6.9, 16.7, probe.FRAME_PROBE_MAX_COMPOSITION_MS):
            self.assertIsNone(probe.frame_composition_failure(median_ms))

    def test_a_throttled_or_unreadable_clock_blocks(self) -> None:
        throttled = probe.frame_composition_failure(93.09)
        self.assertIsNotNone(throttled)
        self.assertIn("93.09ms", throttled)
        self.assertIsNotNone(probe.frame_composition_failure(None))


class StartupQuietEvidenceTests(unittest.TestCase):
    def test_validate_startup_quiet_evidence_rejects_invalid_states(self) -> None:
        checked_at = datetime(2026, 9, 2, 12, 0, tzinfo=UTC)
        source = fixture_source_state()
        host = fixture_host_context()
        cases = [
            (
                "fail status",
                fixture_quiet_evidence(status="FAIL", source=source, host=host),
                "status does not match its samples",
            ),
            (
                "source mismatch",
                fixture_quiet_evidence(
                    source=fixture_source_state(dirty=True),
                    host=host,
                ),
                "different source state",
            ),
            (
                "host mismatch",
                fixture_quiet_evidence(
                    source=source,
                    host=fixture_host_context(active_console_session_id=2),
                ),
                "different host or session",
            ),
            (
                "stale",
                fixture_quiet_evidence(
                    created_at=(checked_at - probe.QUIET_EVIDENCE_MAX_AGE - timedelta(seconds=1)).isoformat(),
                    source=source,
                    host=host,
                ),
                "stale",
            ),
            (
                "future",
                fixture_quiet_evidence(
                    created_at=(checked_at + timedelta(seconds=1)).isoformat(),
                    source=source,
                    host=host,
                ),
                "stale",
            ),
        ]

        for label, evidence, message in cases:
            with self.subTest(label=label):
                with self.assertRaisesRegex(ValueError, message):
                    probe.validate_startup_quiet_evidence(
                        evidence,
                        source=source,
                        host=host,
                        checked_at=checked_at,
                    )

    def test_normalized_quiet_evidence_discards_extra_fields(self) -> None:
        evidence = fixture_quiet_evidence()
        evidence["secret"] = "token"
        evidence["path"] = "C:/private/run.json"
        evidence["window"]["path"] = "C:/private/window"
        evidence["thresholds"]["secret"] = "threshold-token"
        evidence["samples"]["path"] = "C:/private/samples"
        evidence["summary"]["secret"] = "summary-token"
        evidence["failures"] = []

        normalized = probe.normalized_quiet_evidence(evidence)

        self.assertEqual(
            normalized,
            fixture_quiet_evidence(
                created_at=evidence["created_at"],
                source=evidence["source"],
                host=evidence["host"],
            ),
        )
        serialized = json.dumps(normalized, sort_keys=True)
        self.assertNotIn("token", serialized)
        self.assertNotIn("private", serialized)


class StartupCommandTests(unittest.TestCase):
    @staticmethod
    def sample() -> probe.StartupSample:
        return fixture_startup_sample("welcome")

    @staticmethod
    def args(exe: Path, compare: Path, cache_state: str) -> argparse.Namespace:
        return argparse.Namespace(
            exe=exe,
            compare=compare,
            open=None,
            rounds=2,
            warmup=1,
            timeout=30.0,
            milestones=True,
            label=None,
            compare_label=None,
            cache_state=cache_state,
            evidence=None,
            quiet_evidence=None,
            threshold_evidence=None,
            idle_settle=0.0,
        )

    def test_paired_startup_cannot_bypass_formal_labels_or_milestones(self) -> None:
        args = self.args(Path("a.exe"), Path("b.exe"), "warm")
        with self.assertRaisesRegex(SystemExit, "recognized variant labels"):
            probe.cmd_startup(args)

        args.milestones = False
        with self.assertRaisesRegex(SystemExit, "require --milestones"):
            probe.cmd_startup(args)

    def test_no_model_comparison_cannot_use_the_opt_3_alias(self) -> None:
        args = self.args(Path("opt-3.exe"), Path("no-model.exe"), "warm")
        args.label = "opt-3"
        args.compare_label = "no-model"

        with self.assertRaisesRegex(SystemExit, "requires --label full"):
            probe.cmd_startup(args)

    def test_startup_rejects_toolchain_mismatch_before_measurement(self) -> None:
        args = self.args(Path("full.exe"), Path("no-model.exe"), "warm")
        args.label = "full"
        args.compare_label = "no-model"
        args.build_evidence = Path("full-build.json")
        args.compare_build_evidence = Path("no-model-build.json")
        full = fixture_build_evidence("full")
        no_model = fixture_build_evidence("no-model")
        no_model["toolchain"]["rustc"]["release"] = "1.91.0"

        with (
            mock.patch.object(probe, "source_state", return_value=fixture_source_state()),
            mock.patch.object(
                probe, "load_build_evidence", side_effect=[full, no_model]
            ),
            mock.patch.object(probe, "startup_milestones_once") as measure,
        ):
            with self.assertRaisesRegex(SystemExit, "different Rust toolchains"):
                probe.cmd_startup_milestones(args, [args.exe, args.compare])

        measure.assert_not_called()

    def test_startup_evidence_cannot_overwrite_the_open_document(self) -> None:
        args = self.args(Path("full.exe"), Path("no-model.exe"), "warm")
        args.rounds = 10
        args.label = "full"
        args.compare_label = "no-model"
        args.build_evidence = Path("full-build.json")
        args.compare_build_evidence = Path("no-model-build.json")
        args.quiet_evidence = Path("quiet.json")
        args.threshold_evidence = Path("threshold.json")
        args.open = "document.md"
        args.evidence = Path("document.md")

        with self.assertRaisesRegex(SystemExit, "must differ"):
            probe.cmd_startup(args)


class AbbaMeasurementTests(unittest.TestCase):
    def test_shared_scheduler_keeps_structured_samples_separated_in_abba_order(self) -> None:
        order: list[str] = []

        def sample(label: str):
            def measure() -> str:
                order.append(label)
                return f"{label}-{len(order)}"

            return measure

        samples_a, samples_b = metrics.measure_abba_samples(2, sample("A"), sample("B"))

        self.assertEqual(order, ["A", "B", "B", "A", "A", "B", "B", "A"])
        self.assertEqual(samples_a, ("A-1", "A-4", "A-5", "A-8"))
        self.assertEqual(samples_b, ("B-2", "B-3", "B-6", "B-7"))

    def test_metrics_keeps_paired_statistics_for_abba_samples(self) -> None:
        a_samples = iter((10.0, 14.0))
        b_samples = iter((20.0, 22.0))
        order: list[str] = []

        def measure_a() -> float:
            order.append("A")
            return next(a_samples)

        def measure_b() -> float:
            order.append("B")
            return next(b_samples)

        comparison = metrics.measure_abba(1, measure_a, measure_b)

        self.assertEqual(order, ["A", "B", "B", "A"])
        self.assertEqual(comparison.samples_a, (10.0, 14.0))
        self.assertEqual(comparison.samples_b, (20.0, 22.0))
        self.assertEqual(comparison.paired_a, (12.0,))
        self.assertEqual(comparison.paired_b, (21.0,))
        self.assertEqual(comparison.deltas, (9.0,))
        self.assertEqual(comparison.percentages, (75.0,))

    def test_structured_comparison_uses_adjacent_pairs_and_pair_medians(self) -> None:
        samples_a = tuple(
            fixture_startup_sample("welcome", base=base)
            for base in (10.0, 14.0, 100.0, 104.0, 1000.0, 1004.0)
        )
        samples_b = tuple(
            fixture_startup_sample("welcome", base=base)
            for base in (20.0, 22.0, 90.0, 92.0, 1100.0, 1104.0)
        )

        comparison = goal04.milestone_comparison(samples_a, samples_b)

        self.assertEqual(
            comparison["process_created_ms"],
            {
                "paired_a": [12.0, 102.0, 1002.0],
                "paired_b": [21.0, 91.0, 1102.0],
                "b_minus_a": [9.0, -11.0, 100.0],
                "b_minus_a_percent": [
                    75.0,
                    -11.0 / 102.0 * 100,
                    100.0 / 1002.0 * 100,
                ],
                "median_b_minus_a": 9.0,
                "median_b_minus_a_percent": 100.0 / 1002.0 * 100,
            },
        )

    def test_each_caller_retains_its_pair_mean_overflow_behavior(self) -> None:
        with self.assertRaisesRegex(OverflowError, "intermediate overflow"):
            metrics.measure_abba(1, lambda: 1e308, lambda: 1e308)

        samples = (
            fixture_startup_sample("welcome", base=1e308),
            fixture_startup_sample("welcome", base=1e308),
        )
        comparison = goal04.milestone_comparison(samples, samples)
        self.assertEqual(comparison["process_created_ms"]["paired_a"], [float("inf")])

    def test_metrics_rejects_a_zero_paired_baseline(self) -> None:
        with self.assertRaisesRegex(ValueError, "baseline samples must be non-zero"):
            metrics.measure_abba(1, lambda: 0.0, lambda: 1.0)


class StartupProfileContractTests(unittest.TestCase):
    def profile_calls(self, cache_state: str) -> list[tuple[str, Path | None]]:
        from scripts.markturbo_tools.native import lifecycle as native_lifecycle
        from scripts.markturbo_tools.native import runtime as native_runtime

        with tempfile.TemporaryDirectory() as directory:
            exe_a = Path(directory) / "a.exe"
            exe_b = Path(directory) / "b.exe"
            exe_a.write_bytes(b"")
            exe_b.write_bytes(b"")
            calls: list[tuple[str, Path | None]] = []

            def fake_measure(
                exe: Path,
                target: str | None,
                timeout: float,
                *,
                win32: object,
                parent_context: object,
                idle_settle: float,
                profile_root: Path | None = None,
            ) -> probe.StartupSample:
                calls.append((exe.name, profile_root))
                return fixture_startup_sample("welcome")

            with (
                mock.patch.object(
                    native_runtime,
                    "sha256_file",
                    return_value=mock.Mock(sha256="hash"),
                ),
                mock.patch.object(
                    native_lifecycle,
                    "preflight",
                    side_effect=lambda *args, **kwargs: (object(), object()),
                ),
                mock.patch.object(probe, "startup_milestones_once", side_effect=fake_measure),
                mock.patch.object(probe, "summarize_startup_milestones"),
                mock.patch.object(probe, "milestone_comparison", return_value={}),
            ):
                args = StartupCommandTests.args(exe_a, exe_b, cache_state)
                probe.cmd_startup_milestones(args, [exe_a, exe_b])

        return calls

    def test_warm_mode_reuses_distinct_profile_roots_per_variant(self) -> None:
        calls = self.profile_calls("warm")

        a_roots = [profile_root for name, profile_root in calls if name == "a.exe"]
        b_roots = [profile_root for name, profile_root in calls if name == "b.exe"]
        self.assertEqual(len(a_roots), 5)
        self.assertEqual(len(b_roots), 5)
        self.assertTrue(all(root == a_roots[0] for root in a_roots))
        self.assertTrue(all(root == b_roots[0] for root in b_roots))
        self.assertIsNotNone(a_roots[0])
        self.assertIsNotNone(b_roots[0])
        self.assertNotEqual(a_roots[0], b_roots[0])

    def test_fresh_profile_mode_passes_no_profile_root(self) -> None:
        roots = [profile_root for _, profile_root in self.profile_calls("fresh-profile")]
        self.assertEqual(roots, [None] * 10)


class ProcessCleanupTests(unittest.TestCase):
    def test_kill_and_wait_converts_timeout_to_runtime_error(self) -> None:
        process = mock.Mock()
        process.poll.return_value = None
        process.wait.side_effect = subprocess.TimeoutExpired(cmd="probe", timeout=1.5)

        with self.assertRaisesRegex(RuntimeError, "probe process did not exit after termination"):
            probe.kill_and_wait(process, timeout=1.5)

        process.kill.assert_called_once_with()

    def test_evidence_output_cannot_overwrite_an_input(self) -> None:
        path = Path("same.json")
        with self.assertRaisesRegex(ValueError, "must differ"):
            probe.require_distinct_output_path(path, path)


if __name__ == "__main__":
    unittest.main()
