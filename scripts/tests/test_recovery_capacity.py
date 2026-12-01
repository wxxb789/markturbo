"""Unit tests for recovery-capacity output parsing."""

from __future__ import annotations

import contextlib
import io
import unittest
from unittest import mock

from scripts.markturbo_tools import recovery_capacity as harness

DURATION_SECONDS = harness.duration_seconds
PARSE_CAPACITY_OUTPUT = harness.parse_capacity_output
CAPACITY_BUDGET_FAILURE = harness.capacity_budget_failure
CAPACITY_MEASUREMENT = harness.CapacityMeasurement
CAPACITY_ROUND = harness.CapacityRound
SUMMARIZE_CAPACITY = harness.summarize_capacity


VALID_OUTPUT = """\
recovery DPAPI capacity ciphertext total: 124000000
recovery DPAPI capacity batch round 0: 1.2s
recovery DPAPI capacity ciphertext total: 125000000
recovery DPAPI capacity batch round 1: 900ms
recovery DPAPI capacity ciphertext total: 126000000
recovery DPAPI capacity batch round 2: 1.1s
recovery DPAPI capacity batch median: 1.1s; max: 1.2s
"""

MATCHED_TEST_SUMMARY = (
    "running 1 test\n"
    "test recovery::tests::dpapi::recovery_capacity_batch_commits_within_budget ... ok\n"
    "\n"
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 913 filtered out; "
    "finished in 12.34s\n"
)

UNMATCHED_TEST_SUMMARY = (
    "running 0 tests\n"
    "\n"
    "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 914 filtered out; "
    "finished in 0.00s\n"
)


def completed(stdout: str) -> mock.Mock:
    return mock.Mock(returncode=0, stdout=stdout, stderr="")


class DurationParsingTests(unittest.TestCase):
    def test_normalizes_rust_duration_units(self) -> None:
        self.assertEqual(DURATION_SECONDS("5ns"), 5e-9)
        self.assertEqual(DURATION_SECONDS("7µs"), 7e-6)
        self.assertEqual(DURATION_SECONDS("8us"), 8e-6)
        self.assertEqual(DURATION_SECONDS("9.5ms"), 0.0095)
        self.assertEqual(DURATION_SECONDS("1.25s"), 1.25)

    def test_rejects_unknown_duration(self) -> None:
        with self.assertRaisesRegex(ValueError, "unrecognized Rust duration"):
            DURATION_SECONDS("one second")


class CapacityOutputTests(unittest.TestCase):
    def test_parses_complete_consistent_rust_output(self) -> None:
        measurement = PARSE_CAPACITY_OUTPUT(VALID_OUTPUT)

        self.assertEqual([round_result.number for round_result in measurement.rounds], [0, 1, 2])
        self.assertEqual(
            [round_result.ciphertext_bytes for round_result in measurement.rounds],
            [124000000, 125000000, 126000000],
        )
        self.assertEqual(measurement.median_seconds, 1.1)
        self.assertEqual(measurement.max_seconds, 1.2)

    def test_parses_windows_line_endings(self) -> None:
        measurement = PARSE_CAPACITY_OUTPUT(VALID_OUTPUT.replace("\n", "\r\n"))

        self.assertEqual(measurement.median_seconds, 1.1)

    def test_rejects_missing_ciphertext_evidence(self) -> None:
        output = VALID_OUTPUT.replace(
            "recovery DPAPI capacity ciphertext total: 126000000\n", ""
        )

        with self.assertRaisesRegex(ValueError, "expected 3 ciphertext totals, found 2"):
            PARSE_CAPACITY_OUTPUT(output)

    def test_rejects_inconsistent_reported_median(self) -> None:
        output = VALID_OUTPUT.replace("median: 1.1s", "median: 900ms")

        with self.assertRaisesRegex(ValueError, "reported capacity median does not match"):
            PARSE_CAPACITY_OUTPUT(output)

    def test_rejects_inconsistent_reported_max(self) -> None:
        output = VALID_OUTPUT.replace("max: 1.2s", "max: 1.1s")

        with self.assertRaisesRegex(ValueError, "reported capacity max does not match"):
            PARSE_CAPACITY_OUTPUT(output)

    def test_rejects_out_of_order_rounds(self) -> None:
        output = VALID_OUTPUT.replace("round 1: 900ms", "round 3: 900ms")

        with self.assertRaisesRegex(ValueError, "capacity rounds must appear once in order"):
            PARSE_CAPACITY_OUTPUT(output)


class CapacitySummaryTests(unittest.TestCase):
    def test_budget_failure_uses_global_round_maximum(self) -> None:
        measurement = CAPACITY_MEASUREMENT(
            rounds=(
                CAPACITY_ROUND(0, 7.9, 124000000),
                CAPACITY_ROUND(1, 8.01, 125000000),
                CAPACITY_ROUND(2, 7.8, 126000000),
            ),
            median_seconds=7.9,
            max_seconds=8.01,
        )

        summary = SUMMARIZE_CAPACITY([measurement])

        self.assertEqual(summary.round_count, 3)
        self.assertIn("8.010000000s exceeds", CAPACITY_BUDGET_FAILURE(summary))


class MainExecutionTests(unittest.TestCase):
    def test_main_requires_windows_before_parsing_or_launching_cargo(self) -> None:
        stderr = io.StringIO()
        with (
            mock.patch.object(harness.sys, "platform", "linux"),
            mock.patch.object(harness, "parse_args") as parse_args,
            mock.patch.object(harness, "run_cargo_invocation") as run_cargo,
            contextlib.redirect_stderr(stderr),
        ):
            self.assertEqual(harness.main([]), 2)

        parse_args.assert_not_called()
        run_cargo.assert_not_called()
        self.assertIn("requires Windows", stderr.getvalue())

    def test_main_reports_a_cargo_failure(self) -> None:
        stderr = io.StringIO()
        with (
            mock.patch.object(harness.sys, "platform", "win32"),
            mock.patch.object(harness, "run_cargo_invocation", side_effect=RuntimeError("cargo failed")),
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(stderr),
        ):
            self.assertEqual(harness.main(["--invocations", "1"]), 1)

        self.assertIn("invocation 1 failed: cargo failed", stderr.getvalue())

    def test_main_fails_when_the_global_capacity_budget_is_exceeded(self) -> None:
        measurement = CAPACITY_MEASUREMENT(
            rounds=(
                CAPACITY_ROUND(0, 8.1, 1),
                CAPACITY_ROUND(1, 7.9, 2),
                CAPACITY_ROUND(2, 7.8, 3),
            ),
            median_seconds=7.9,
            max_seconds=8.1,
        )
        stderr = io.StringIO()
        with (
            mock.patch.object(harness.sys, "platform", "win32"),
            mock.patch.object(harness, "run_cargo_invocation", return_value=measurement),
            contextlib.redirect_stdout(io.StringIO()),
            contextlib.redirect_stderr(stderr),
        ):
            self.assertEqual(harness.main(["--invocations", "1"]), 1)

        self.assertIn("exceeds the 8-second", stderr.getvalue())

    def test_main_reports_pass_after_all_invocations_meet_the_budget(self) -> None:
        measurement = PARSE_CAPACITY_OUTPUT(VALID_OUTPUT)
        stdout = io.StringIO()
        with (
            mock.patch.object(harness.sys, "platform", "win32"),
            mock.patch.object(harness, "run_cargo_invocation", return_value=measurement) as run_cargo,
            contextlib.redirect_stdout(stdout),
            contextlib.redirect_stderr(io.StringIO()),
        ):
            self.assertEqual(harness.main(["--invocations", "2"]), 0)

        self.assertEqual(run_cargo.call_count, 2)
        self.assertIn("PASS: all capacity rounds", stdout.getvalue())


class CargoInvocationTests(unittest.TestCase):
    def test_command_selects_mt_core_with_the_exact_nested_test_name(self) -> None:
        self.assertEqual(
            harness.RUST_TEST,
            "recovery::tests::dpapi::recovery_capacity_batch_commits_within_budget",
        )
        self.assertEqual(
            harness.cargo_command(),
            [
                "cargo",
                "test",
                "-p",
                "mt-core",
                "--release",
                "--locked",
                "--lib",
                harness.RUST_TEST,
                "--",
                "--ignored",
                "--exact",
                "--nocapture",
            ],
        )

    def test_matched_test_count_reads_the_single_summary(self) -> None:
        self.assertEqual(
            harness.matched_test_count(MATCHED_TEST_SUMMARY + VALID_OUTPUT), 1
        )
        with self.assertRaisesRegex(ValueError, "expected one passed-test summary"):
            harness.matched_test_count(VALID_OUTPUT)
        with self.assertRaisesRegex(ValueError, "expected one passed-test summary"):
            harness.matched_test_count(MATCHED_TEST_SUMMARY + MATCHED_TEST_SUMMARY)

    def test_run_rejects_a_filter_that_matches_no_tests(self) -> None:
        with mock.patch.object(
            harness.subprocess, "run", return_value=completed(UNMATCHED_TEST_SUMMARY)
        ):
            with self.assertRaisesRegex(RuntimeError, "matched no tests"):
                harness.run_cargo_invocation()

    def test_run_parses_a_matched_ignored_test(self) -> None:
        with mock.patch.object(
            harness.subprocess,
            "run",
            return_value=completed(MATCHED_TEST_SUMMARY + VALID_OUTPUT),
        ):
            measurement = harness.run_cargo_invocation()

        self.assertEqual(measurement.median_seconds, 1.1)
        self.assertEqual(measurement.max_seconds, 1.2)


if __name__ == "__main__":
    unittest.main()
