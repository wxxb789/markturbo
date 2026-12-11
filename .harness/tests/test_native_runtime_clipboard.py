"""Clipboard open-retry and settlement verification tests for native runtime."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import hashlib
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest import mock

from markturbo_tools.native import app as native_app, app as native_app, runtime, win32 as native_win32, win32 as native_win32

from ._native_support import HASH, minimal_pe

from ._native_support import HASH, OwnedKernel, launch_owned, minimal_pe, owned_harness


class ClipboardOpenRetryTests(unittest.TestCase):
    """Another process holding the clipboard for a moment is contention, not an
    unavailable clipboard: the open is retried until a deadline."""

    def fake_clock(self) -> tuple[list[float], Any, Any]:
        now = [0.0]
        return now, (lambda: now[0]), (lambda seconds: now.__setitem__(0, now[0] + seconds))

    def test_a_briefly_held_clipboard_opens_on_a_retry(self) -> None:
        attempts = iter([False, False, True])
        _, clock, sleep = self.fake_clock()
        self.assertEqual(
            native_win32.open_clipboard_with_retry(
                lambda: next(attempts), lambda: True, clock=clock, sleep=sleep
            ),
            3,
        )

    def test_a_clipboard_held_past_the_deadline_blocks_with_content_free_diagnostics(self) -> None:
        now, clock, sleep = self.fake_clock()
        calls = []

        def held() -> bool:
            calls.append(now[0])
            return False

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.open_clipboard_with_retry(held, lambda: True, clock=clock, sleep=sleep)

        self.assertEqual(raised.exception.code, "CLIPBOARD_UNAVAILABLE")
        self.assertEqual(
            raised.exception.diagnostics,
            {"clipboard_open_attempts": len(calls), "clipboard_owner_window_present": True},
        )
        # The whole ~3 s window is retried, not a single attempt.
        self.assertEqual(native_win32.CLIPBOARD_OPEN_TIMEOUT_SECONDS, 3.0)
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_OPEN_TIMEOUT_SECONDS)
        self.assertGreater(len(calls), 100)


class ClipboardSettlementTests(unittest.TestCase):
    """A write is verified only after the clipboard's change count settles."""

    def fake_clock(self) -> tuple[list[float], Any, Any]:
        now = [0.0]
        return now, (lambda: now[0]), (lambda seconds: now.__setitem__(0, now[0] + seconds))

    def test_a_write_is_verified_after_the_sequence_number_settles(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        retries = native_win32.write_clipboard_text_verified(
            "sentinel",
            write,
            lambda _timeout=None: clipboard[0],
            lambda: sequence[0],
            clock=clock,
            sleep=sleep,
        )

        self.assertEqual((retries, writes, clipboard[0]), (0, ["sentinel"], "sentinel"))
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_SETTLE_SECONDS)
        self.assertLess(now[0], native_win32.CLIPBOARD_SETTLE_TIMEOUT_SECONDS)

    def test_the_verify_shares_one_deadline_with_the_open_and_read(self) -> None:
        now, clock, sleep = self.fake_clock()
        clipboard: list[str | None] = [None]
        write_timeouts: list[float | None] = []
        read_timeouts: list[float | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            write_timeouts.append(timeout)
            now[0] += 2.9
            clipboard[0] = value

        def read(timeout: float | None = None) -> str | None:
            read_timeouts.append(timeout)
            now[0] += 2.9
            return clipboard[0]

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: 5, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(write_timeouts, [native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS])
        self.assertAlmostEqual(read_timeouts[0], 1.94, places=6)
        self.assertGreater(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)

    def test_a_settle_that_never_quiets_is_a_failed_attempt_never_a_read(self) -> None:
        now, clock, sleep = self.fake_clock()
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        reads: list[object] = []
        moves = [0]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value

        def moving() -> int:
            moves[0] += 1
            return moves[0]

        def read(timeout: float | None = None) -> str | None:
            reads.append(timeout)
            return clipboard[0]

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, moving, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(reads, [])
        self.assertEqual(len(writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS - 1)
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_SETTLE_TIMEOUT_SECONDS)
        self.assertLessEqual(
            now[0],
            native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS + native_win32.CLIPBOARD_SETTLE_POLL_SECONDS,
        )

    def test_a_relay_that_replaces_the_write_costs_one_rewrite_and_is_counted(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        replacements = [1]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str | None:
            if replacements[0]:
                replacements[0] -= 1
                clipboard[0] = "relay content"
                sequence[0] += 1
            return clipboard[0]

        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            retries = native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
            )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual((retries, writes), (1, ["sentinel", "sentinel"]))
        self.assertEqual(clipboard[0], "sentinel")
        self.assertEqual(metrics.counters["clipboard_retries"], 1)

    def test_a_sequence_that_moves_during_the_verify_read_costs_one_rewrite(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        reads: list[object] = []
        tampered = [1]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            if tampered[0]:
                tampered[0] -= 1
                sequence[0] += 1
                now[0] += 0.22
            return "sentinel"

        retries = native_win32.write_clipboard_text_verified(
            "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
        )

        self.assertEqual((retries, writes), (1, ["sentinel", "sentinel"]))
        self.assertEqual(len(reads), 2)
        self.assertEqual(clipboard[0], "sentinel")

    def test_a_read_that_fails_transiently_costs_one_retry(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        failures = [1]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str | None:
            if failures[0]:
                failures[0] -= 1
                raise runtime.HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")
            return clipboard[0]

        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            retries = native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
            )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(
            (retries, writes, clipboard[0]), (1, ["sentinel", "sentinel"], "sentinel")
        )
        self.assertEqual(metrics.counters["clipboard_retries"], 1)

    def test_a_read_that_fails_with_another_code_still_blocks(self) -> None:
        now, clock, sleep = self.fake_clock()
        writes: list[str | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)

        def read(timeout: float | None = None) -> str | None:
            raise runtime.HarnessBlocked("CLIPBOARD_CONTAINS_NON_TEXT")

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: 5, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_CONTAINS_NON_TEXT")
        self.assertEqual(len(writes), 1)

    def test_a_write_the_relay_keeps_replacing_blocks_after_the_attempt_budget(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str | None:
            clipboard[0] = "relay content"
            sequence[0] += 1
            return clipboard[0]

        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            with self.assertRaises(runtime.HarnessBlocked) as raised:
                native_win32.write_clipboard_text_verified(
                    "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
                )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(len(writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)
        self.assertEqual(
            metrics.counters["clipboard_retries"], native_win32.CLIPBOARD_VERIFY_ATTEMPTS - 1
        )

    def test_a_write_the_relay_keeps_replacing_ends_at_the_time_budget(self) -> None:
        now, clock, sleep = self.fake_clock()
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        moves = [0]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value

        def moving() -> int:
            moves[0] += 1
            return moves[0]

        def read(timeout: float | None = None) -> str | None:
            clipboard[0] = "relay content"
            return clipboard[0]

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, moving, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)
        self.assertLess(len(writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)

    def test_a_settled_read_retries_a_transiently_empty_clipboard(self) -> None:
        now, clock, sleep = self.fake_clock()
        values = iter([None, "user clipboard"])
        reads: list[object] = []

        def read(timeout: float | None = None) -> str | None:
            reads.append(None)
            return next(values)

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertEqual(value, "user clipboard")
        self.assertEqual(len(reads), 2)

    def test_a_snapshot_read_that_fails_transiently_reads_the_text(self) -> None:
        now, clock, sleep = self.fake_clock()
        failures = [1]
        reads: list[object] = []

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            if failures[0]:
                failures[0] -= 1
                raise runtime.HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")
            return "user clipboard"

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertEqual(value, "user clipboard")
        self.assertEqual(len(reads), 2)

    def test_a_snapshot_read_that_keeps_failing_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            raise runtime.HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)

    def test_a_snapshot_read_that_fails_with_another_code_still_blocks(self) -> None:
        now, clock, sleep = self.fake_clock()

        def read(timeout: float | None = None) -> str:
            raise runtime.HarnessBlocked("CLIPBOARD_CONTAINS_NON_TEXT")

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.read_clipboard_text_settled(
                read, sequence=lambda: 5, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_CONTAINS_NON_TEXT")

    def test_a_settled_read_retries_a_sequence_that_moves_during_the_read(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [5]
        clipboard: list[str | None] = ["user clipboard"]
        moved = [False]

        reads: list[object] = []

        def read(timeout: float | None = None) -> str | None:
            reads.append(timeout)
            if not moved[0]:
                moved[0] = True
                now[0] += 0.22
                sequence[0] += 1
            return clipboard[0]

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: sequence[0], clock=clock, sleep=sleep
        )

        self.assertEqual(value, "user clipboard")
        self.assertEqual(len(reads), 2)

    def test_a_non_empty_read_at_the_deadline_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            now[0] = native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS + 0.02
            return "relay text"

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)

    def test_a_clipboard_with_no_text_reads_as_none_not_a_failure(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(None)

        self.assertIsNone(
            native_win32.read_clipboard_text_settled(
                read, sequence=lambda: 5, clock=clock, sleep=sleep
            )
        )
        self.assertEqual(len(reads), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)

    def test_a_transiently_empty_read_that_then_never_settles_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        moved = [False]
        calls = [0]

        def sequence() -> int:
            calls[0] += 1
            return calls[0] if moved[0] else 5

        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(timeout)
            moved[0] = True

        value = native_win32.read_clipboard_text_settled(
            read, sequence=sequence, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)

    def test_an_empty_read_that_exhausts_the_budget_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(timeout)
            now[0] = native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS - 0.15

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)

    def test_a_transiently_empty_read_at_the_deadline_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(timeout)
            now[0] = native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS + 0.02

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)

    def test_a_snapshot_that_never_settles_reads_as_unknown_not_empty(self) -> None:
        now = [0.0]
        sequence = [0]

        def sleep(seconds: float) -> None:
            now[0] += seconds
            sequence[0] += 1

        reads: list[object] = []

        def read(timeout: float | None = None) -> str | None:
            reads.append(timeout)
            return "intermediate text"

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: sequence[0], clock=lambda: now[0], sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(reads, [])
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)




if __name__ == "__main__":
    unittest.main()
