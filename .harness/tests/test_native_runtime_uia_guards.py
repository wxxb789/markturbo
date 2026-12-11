"""Overwrite guard, timeout, clipboard relay, and foreground recovery tests."""

from __future__ import annotations

import time

import ctypes

import contextlib
import io
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from markturbo_tools.native import (
    app as native_app,
    goal02 as HARNESS,
    lifecycle as native_lifecycle,
    runtime,
    selectors,
    win32 as native_win32,
)

from ._native_support import (
    HASH,
    FakeControl,
    FakeElementInfo,
    FakeEditorWin32,
    FakeRoot,
    FakeUIAWrapper,
    FreshRootFactory,
    editor_control,
    editor_harness,
    native_harness,
    running_app,
)


class OverwriteGuardTests(unittest.TestCase):
    """Keep mine's Overwrite guard card: only its Overwrite press writes."""

    def conflict_scenario(
        self,
        *,
        keep_mine_writes: bool = False,
        overwrite_writes: bool = False,
        overwrite_writes_cancelled: bool = False,
    ) -> tuple[object, object, Path]:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        keep_mine = FakeControl(HARNESS.KEEP_MINE_AUTOMATION_ID, "Button", name="Keep mine")
        overwrite = FakeControl(
            HARNESS.OVERWRITE_GUARD_BUTTON_AUTOMATION_IDS["Overwrite"],
            "Button",
            name=HARNESS.OVERWRITE_GUARD_BUTTON_NAMES["Overwrite"],
        )
        cancel = FakeControl(
            HARNESS.OVERWRITE_GUARD_BUTTON_AUTOMATION_IDS["Cancel"],
            "Button",
            name=HARNESS.OVERWRITE_GUARD_BUTTON_NAMES["Cancel"],
        )
        heading = FakeControl("", "Text", name=HARNESS.OVERWRITE_GUARD_HEADING)
        harness = native_harness(
            FreshRootFactory([FakeRoot([keep_mine, overwrite, cancel, heading])])
        )
        harness.root = Path(directory.name)
        app = running_app()
        workspace = harness.root / "cases" / HARNESS.CASE_LIFECYCLE_SESSION / "workspace"
        workspace.mkdir(parents=True)
        document = (workspace / "guarded.md").resolve()
        runtime.write_durable(document, HARNESS.ORIGINAL_BYTES)
        cancelled = HARNESS.CANCEL_EDIT.encode("utf-8")
        confirmed = HARNESS.CONFIRM_EDIT.encode("utf-8")
        # The scenarios edit distinct bytes; the confirmed overwrite must
        # write only the second edit's, never the cancelled first edit's.
        harness.replace_editor = mock.Mock(
            side_effect=[
                runtime.fingerprint_bytes(cancelled),
                runtime.fingerprint_bytes(confirmed),
            ]
        )
        # Cancel must read the first edit back; the readback helper itself is
        # covered by SourceEditorTests and the goal-02 fakes.
        harness.editor_fingerprint = mock.Mock(
            return_value=runtime.fingerprint_bytes(cancelled)
        )
        harness.save_via_menu = mock.Mock()
        harness.wait_name = mock.Mock()
        harness.find_control = mock.Mock(return_value=keep_mine)
        # The refused Save leaves the conflict notice up; a write resolves it.
        conflict = {"open": True}

        def name_present(_app: object, name: str, _type: str) -> bool:
            return name == native_app.CONFLICT_HEADING and conflict["open"]

        harness.name_present = name_present

        def written(value: bytes) -> None:
            runtime.write_durable(document, value)
            conflict["open"] = False

        def pressed(control: object, _code: str) -> None:
            source = getattr(control, "control", control)
            if source is keep_mine and keep_mine_writes:
                written(cancelled)
            if source is overwrite and overwrite_writes:
                written(confirmed)
            if source is overwrite and overwrite_writes_cancelled:
                written(cancelled)

        harness.click_control = mock.Mock(side_effect=pressed)
        aimed: list[object] = []
        harness.aim_control = mock.Mock(
            side_effect=lambda _app, control, _code: aimed.append(control)
        )

        def pressed_aimed(_app: object, code: str, last_sample: object = None) -> None:
            if callable(last_sample):
                last_sample()
            pressed(aimed[-1], code)

        harness.click_aimed_control = mock.Mock(side_effect=pressed_aimed)
        return harness, app, document

    def test_external_conflict_overwrites_only_after_the_guard_confirms(self) -> None:
        harness, app, document = self.conflict_scenario(overwrite_writes=True)
        observations = harness.external_modification(app, document)
        confirmed = runtime.fingerprint_bytes(HARNESS.CONFIRM_EDIT.encode("utf-8"))
        self.assertEqual(
            observations["external_modification_overwritten_source"],
            observations["external_modification_confirmed_editor"],
        )
        self.assertEqual(
            observations["external_modification_confirmed_editor"], confirmed.evidence()
        )
        self.assertNotEqual(
            observations["external_modification_cancel_editor"],
            observations["external_modification_confirmed_editor"],
        )
        self.assertEqual(harness.find_control.call_count, 2)
        self.assertTrue(observations["external_modification_cancel_kept_editor"])
        self.assertEqual(
            [call.args[1:3] for call in harness.find_control.call_args_list],
            [(HARNESS.KEEP_MINE_AUTOMATION_ID, "Button")] * 2,
        )
        pressed = [call.args[0] for call in harness.click_control.call_args_list]
        self.assertEqual(len(pressed), 3)
        self.assertIs(pressed[0], harness.find_control.return_value)
        self.assertIs(pressed[2], harness.find_control.return_value)
        self.assertEqual(
            pressed[1].element_info.automation_id,
            HARNESS.OVERWRITE_GUARD_BUTTON_AUTOMATION_IDS["Cancel"],
        )
        harness.click_aimed_control.assert_called_once()
        aimed = harness.aim_control.call_args_list[0].args[1]
        self.assertEqual(
            aimed.element_info.automation_id,
            HARNESS.OVERWRITE_GUARD_BUTTON_AUTOMATION_IDS["Overwrite"],
        )

    def test_external_conflict_fails_when_keep_mine_writes_without_the_guard(self) -> None:
        harness, app, document = self.conflict_scenario(keep_mine_writes=True)
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.external_modification(app, document)
        self.assertEqual(raised.exception.code, "KEEP_MINE_WROTE_BEFORE_CONFIRMATION")
        self.assertEqual(harness.click_control.call_count, 2)

    def test_external_conflict_fails_when_the_guard_overwrite_never_writes(self) -> None:
        harness, app, document = self.conflict_scenario()
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.external_modification(app, document)
        self.assertEqual(raised.exception.code, "OVERWRITE_SAVE_TIMEOUT")

    def test_external_conflict_does_not_credit_the_cancelled_edits_bytes(self) -> None:
        harness, app, document = self.conflict_scenario(overwrite_writes_cancelled=True)
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.external_modification(app, document)
        self.assertEqual(raised.exception.code, "OVERWRITE_SAVE_TIMEOUT")


class SourceEditorTests(unittest.TestCase):
    def test_source_editor_focus_reads_uia_without_refocusing(self) -> None:
        class FakeControl:
            def has_keyboard_focus(self):
                return True

        class FakeHarness:
            def control_by_name(self, hwnd, name, control_type, mismatch_code):
                self.lookup = (hwnd, name, control_type, mismatch_code)
                return FakeControl()

        harness = FakeHarness()
        app = type("App", (), {"hwnd": 42})()

        self.assertTrue(native_app.NativeHarness.source_editor_has_focus(harness, app))
        self.assertEqual(
            harness.lookup, (42, selectors.EDITOR_NAME, "Edit", "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH")
        )

        class BrokenHarness:
            def control_by_name(self, *_args):
                raise RuntimeError("UNIQUE-DOCUMENT-CONTENT")

        with self.assertRaises(runtime.HarnessFailure) as raised:
            native_app.NativeHarness.source_editor_has_focus(BrokenHarness(), app)
        self.assertEqual(
            (raised.exception.code, raised.exception.detail),
            ("SOURCE_EDITOR_FOCUS_QUERY_FAILED", "RuntimeError"),
        )


class FakeClock:
    """Harness time that only moves when the harness sleeps or a step costs time."""

    def __init__(self) -> None:
        self.now = 100.0

    def clock(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.now += seconds


class NestedTimeoutTests(unittest.TestCase):
    def test_a_copy_wait_inside_an_exact_bytes_wait_ends_with_the_outer_deadline(self) -> None:
        # The copy never arrives. Before, every read waited a whole ui_timeout
        # (15 s) for the clipboard, so a 5 s wait could run for 15 s or more.
        fake = FakeClock()
        win32 = FakeEditorWin32("UNIQUE-DOCUMENT-CONTENT", copies=[None] * 10_000)
        harness, _editor = editor_harness(win32, timeout=15.0)
        harness.clock, harness.sleep = fake.clock, fake.sleep
        copy_waits: list[float] = []
        read_editor_text = harness.read_editor_text

        def measured_copy_wait(app: object, editor: object = None) -> str:
            started = fake.now
            try:
                return read_editor_text(app, editor)
            finally:
                copy_waits.append(fake.now - started)

        harness.read_editor_text = measured_copy_wait
        started = fake.now

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.wait_editor_fingerprint(running_app(), runtime.fingerprint_text("x"), 5.0)

        self.assertEqual(raised.exception.code, "EDITOR_TEXT_TIMEOUT")
        # At most one outer poll interval past the deadline.
        self.assertLessEqual(fake.now - started, 5.0 + 0.1 + 1e-6)
        self.assertGreater(len(copy_waits), 1)
        self.assertLessEqual(
            max(copy_waits), native_app.INNER_WAIT_SECONDS + native_app.CLIPBOARD_POLL_SECONDS
        )
        self.assertIsNone(harness._deadline)

    def test_an_editor_that_never_appears_keeps_its_own_code(self) -> None:
        fake = FakeClock()
        harness, _editor = editor_harness(FakeEditorWin32(), timeout=15.0)
        harness.clock, harness.sleep = fake.clock, fake.sleep

        def missing_editor(_app: object) -> None:
            fake.now += 0.5
            raise runtime.HarnessFailure("SOURCE_EDITOR_UIA_TIMEOUT")

        harness.read_editor_fingerprint = missing_editor

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.wait_editor_fingerprint(running_app(), None, 2.0)

        self.assertEqual(raised.exception.code, "SOURCE_EDITOR_UIA_TIMEOUT")

    def test_a_copy_wait_on_its_own_keeps_the_ui_timeout(self) -> None:
        fake = FakeClock()
        win32 = FakeEditorWin32()
        win32.clipboard = None
        harness, _editor = editor_harness(win32, timeout=7.0)
        harness.clock, harness.sleep = fake.clock, fake.sleep

        with self.assertRaises(runtime.HarnessFailure):
            harness.wait_clipboard_text("COPY_TIMEOUT")

        self.assertGreaterEqual(fake.now - 100.0, 7.0)

    def test_measured_milliseconds_end_at_the_copy_not_after_clipboard_retries(self) -> None:
        fake = FakeClock()
        win32 = FakeEditorWin32("after", copies=["before", "after"])
        harness, _editor = editor_harness(win32, timeout=15.0)
        harness.clock, harness.sleep = fake.clock, fake.sleep
        read = harness.read_text_clipboard

        def slow_read() -> str | None:
            # Every clipboard read costs the harness 0.5 s of contention.
            fake.now += 0.5
            return read()

        harness.read_text_clipboard = slow_read
        sample_times: list[float] = []
        send_shortcut = win32.send_shortcut

        def shortcut(hwnd: int, key: int) -> None:
            send_shortcut(hwnd, key)
            if key == native_win32.VK_C:
                sample_times.append(fake.now)

        win32.send_shortcut = shortcut
        started = fake.now

        actual, elapsed_ms = harness.wait_editor_fingerprint(
            running_app(), runtime.fingerprint_text("after"), 15.0
        )

        self.assertEqual(actual, runtime.fingerprint_text("after"))
        self.assertEqual(len(sample_times), 2)
        self.assertAlmostEqual(elapsed_ms, (sample_times[-1] - started) * 1000)
        self.assertLess(elapsed_ms, (fake.now - started) * 1000)


class RelayingClipboardWin32(FakeEditorWin32):
    """The Remote Desktop relay replaces the clipboard on the read after a write."""

    def __init__(self, document: str, replacements: int) -> None:
        super().__init__(document)
        self.replacements = replacements
        self.raw_writes: list[str | None] = []

    def raw_write(self, value: str | None, timeout: float | None = None) -> None:
        self.raw_writes.append(value)
        self.clipboard = value
        self.sequence += 1

    def relay_read(self, timeout: float | None = None) -> str | None:
        self.read_clipboard(timeout)
        if self.replacements:
            self.replacements -= 1
            self.clipboard = "relay content"
            self.sequence += 1
        return self.clipboard


class ClipboardRelayTests(unittest.TestCase):
    """A relay that replaces a write mid-verify is rewritten until it reads
    back."""

    def relay_harness(self, win32: RelayingClipboardWin32) -> object:
        harness = native_harness(FreshRootFactory([FakeRoot([editor_control()])]), 1.0)
        harness.win32 = win32
        harness.read_text_clipboard = win32.relay_read
        harness.clipboard_sequence_number = lambda: win32.sequence
        now = [0.0]
        harness.clock = lambda: now[0]
        harness.sleep = lambda seconds: now.__setitem__(0, now[0] + seconds)
        return harness

    def test_a_relay_that_replaces_the_sentinel_once_costs_one_retry(self) -> None:
        win32 = RelayingClipboardWin32("text", replacements=1)
        harness = self.relay_harness(win32)
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            with mock.patch.object(native_app, "write_clipboard_text", win32.raw_write):
                actual = harness.read_editor_fingerprint(running_app())
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(actual, runtime.fingerprint_text("text"))
        self.assertEqual(len(win32.raw_writes), 2)
        self.assertNotEqual(win32.raw_writes[0], "relay content")
        self.assertEqual(win32.raw_writes[0], win32.raw_writes[1])
        self.assertEqual(win32.clipboard, "text")
        self.assertEqual(metrics.counters["clipboard_retries"], 1)

    def test_a_relay_that_keeps_replacing_the_sentinel_blocks_after_the_budget(self) -> None:
        win32 = RelayingClipboardWin32("text", replacements=10_000)
        harness = self.relay_harness(win32)
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            with mock.patch.object(native_app, "write_clipboard_text", win32.raw_write):
                with self.assertRaises(runtime.HarnessBlocked) as raised:
                    harness.read_editor_fingerprint(running_app())
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(len(win32.raw_writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)
        self.assertEqual(
            metrics.counters["clipboard_retries"], native_win32.CLIPBOARD_VERIFY_ATTEMPTS - 1
        )

    def test_a_copy_matching_a_harness_write_is_accepted_once_it_lands(self) -> None:
        win32 = RelayingClipboardWin32("pasted text", replacements=0)
        harness = self.relay_harness(win32)

        with mock.patch.object(native_app, "write_clipboard_text", win32.raw_write):
            harness.write_text_clipboard("pasted text")
            self.assertEqual(
                harness.read_editor_fingerprint(running_app()),
                runtime.fingerprint_text("pasted text"),
            )


class ForegroundCauseTests(unittest.TestCase):
    class RefusingUser32:
        def IsIconic(self, _hwnd):
            return 0

        def ShowWindow(self, _hwnd, _command):
            return 1

        def BringWindowToTop(self, _hwnd):
            return 1

        def SetForegroundWindow(self, _hwnd):
            return 0

        def GetForegroundWindow(self):
            return 456

    def refusing_win32(self) -> native_win32.Win32:
        win32 = object.__new__(native_win32.Win32)
        win32.user32 = self.RefusingUser32()
        win32.send_inputs = lambda _inputs: None
        return win32

    def test_a_lost_foreground_reports_the_session_or_desktop_cause(self) -> None:
        for cause in ("SESSION_NOT_ACTIVE", "INPUT_DESKTOP_MISMATCH", "INPUT_DESKTOP_LOCKED"):
            with self.subTest(cause=cause):
                win32 = self.refusing_win32()
                win32.interactive_session_blocker = lambda cause=cause: runtime.HarnessBlocked(cause)

                with self.assertRaises(runtime.HarnessBlocked) as raised:
                    win32.require_foreground(123, timeout=0.0)

                self.assertEqual(raised.exception.code, cause)
                self.assertEqual(raised.exception.diagnostics["foreground_hwnd"], 456)

    def test_the_foreground_has_one_timeout_whatever_the_caller_asks(self) -> None:
        win32 = self.refusing_win32()
        win32.interactive_session_blocker = lambda: None
        now = [0.0]

        def clock() -> float:
            return now[0]

        def sleep(seconds: float) -> None:
            now[0] += seconds

        stderr = io.StringIO()
        with (
            mock.patch.object(time, "perf_counter", clock),
            mock.patch.object(time, "sleep", sleep),
            contextlib.redirect_stderr(stderr),
            self.assertRaises(runtime.HarnessBlocked),
        ):
            win32.require_foreground(123, timeout=15.0)

        self.assertGreaterEqual(now[0], native_win32.FOREGROUND_TIMEOUT_SECONDS)
        self.assertLess(now[0], native_win32.FOREGROUND_TIMEOUT_SECONDS + 0.1)
        # Another window holds the foreground: no recovery prompt, no wait.
        self.assertEqual(stderr.getvalue(), "")


class ForegroundRecoveryUser32:
    """A session whose foreground the operator can lose and give back."""

    def __init__(self, foreground: int = 0, iconic: bool = False) -> None:
        self.foreground = foreground
        self.iconic = iconic
        self.restored_at: float | None = None
        self.now = [0.0]
        self.calls: list[tuple[str, ...]] = []

    def current(self) -> int:
        if self.foreground == 0 and self.restored_at is not None and self.now[0] >= self.restored_at:
            self.foreground = 456  # the operator's Remote Desktop window
        return self.foreground

    def IsIconic(self, _hwnd):
        self.calls.append(("IsIconic",))
        return int(self.iconic)

    def ShowWindow(self, _hwnd, command):
        self.calls.append(("ShowWindow", command))
        self.iconic = False
        return 1

    def BringWindowToTop(self, _hwnd):
        return 1

    def SetForegroundWindow(self, hwnd):
        self.calls.append(("SetForegroundWindow",))
        # Windows grants the foreground only while the session has one.
        if self.current() != 0:
            self.foreground = hwnd
        return self.foreground == hwnd

    def GetForegroundWindow(self):
        return self.current()


class ForegroundRecoveryTests(unittest.TestCase):
    def win32(self, user32: ForegroundRecoveryUser32) -> native_win32.Win32:
        win32 = object.__new__(native_win32.Win32)
        win32.user32 = user32
        win32.send_inputs = lambda _inputs: None
        win32.interactive_session_blocker = lambda: None
        win32.clock = lambda: user32.now[0]
        win32.sleep = lambda seconds: user32.now.__setitem__(0, user32.now[0] + seconds)
        return win32

    def require(self, win32: native_win32.Win32) -> tuple[str, runtime.RunMetrics]:
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        stderr = io.StringIO()
        try:
            with contextlib.redirect_stderr(stderr):
                win32.require_foreground(123)
        finally:
            runtime._ACTIVE_METRICS.reset(token)
        return stderr.getvalue(), metrics

    def test_a_window_already_in_the_foreground_is_left_alone(self) -> None:
        user32 = ForegroundRecoveryUser32(foreground=123)

        self.require(self.win32(user32))

        self.assertEqual(user32.calls, [])

    def test_only_a_minimized_window_is_restored(self) -> None:
        for iconic, restores in ((False, []), (True, [("ShowWindow", native_win32.SW_RESTORE)])):
            with self.subTest(iconic=iconic):
                user32 = ForegroundRecoveryUser32(foreground=456, iconic=iconic)

                self.require(self.win32(user32))

                self.assertEqual(user32.foreground, 123)
                self.assertEqual([call for call in user32.calls if call[0] == "ShowWindow"], restores)

    def test_a_session_without_a_foreground_asks_once_and_recovers_once(self) -> None:
        user32 = ForegroundRecoveryUser32(foreground=0)
        user32.restored_at = 12.0

        prompt, metrics = self.require(self.win32(user32))

        self.assertEqual(prompt, native_win32.FOREGROUND_RECOVERY_PROMPT + "\n")
        self.assertEqual(user32.foreground, 123)
        self.assertEqual(metrics.counters["foreground_recoveries"], 1)
        self.assertLess(user32.now[0], 12.0 + 1.0)

    def test_the_recovery_wait_alone_never_activates(self) -> None:
        user32 = ForegroundRecoveryUser32(foreground=0)
        user32.restored_at = 1.0
        win32 = self.win32(user32)
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            with contextlib.redirect_stderr(io.StringIO()) as stderr:
                win32.wait_foreground_recovery()
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(user32.foreground, 456)
        self.assertEqual([call for call in user32.calls if call[0] == "SetForegroundWindow"], [])
        self.assertEqual(stderr.getvalue(), native_win32.FOREGROUND_RECOVERY_PROMPT + "\n")
        self.assertEqual(metrics.counters["foreground_recoveries"], 1)

    def test_a_foreground_that_never_returns_blocks_after_the_recovery_window(self) -> None:
        user32 = ForegroundRecoveryUser32(foreground=0)

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.require(self.win32(user32))

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertEqual(raised.exception.diagnostics["foreground_hwnd"], 0)
        self.assertGreaterEqual(
            user32.now[0], native_win32.FOREGROUND_TIMEOUT_SECONDS + native_win32.FOREGROUND_RECOVERY_SECONDS
        )
        self.assertLess(
            user32.now[0], native_win32.FOREGROUND_TIMEOUT_SECONDS + native_win32.FOREGROUND_RECOVERY_SECONDS + 1
        )

    def test_a_recovery_that_hands_the_foreground_to_another_window_still_blocks(self) -> None:
        user32 = ForegroundRecoveryUser32(foreground=0)
        user32.restored_at = 1.0 + native_win32.FOREGROUND_TIMEOUT_SECONDS
        user32.SetForegroundWindow = lambda _hwnd: 0  # the retry is refused too
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            with contextlib.redirect_stderr(io.StringIO()) as stderr:
                with self.assertRaises(runtime.HarnessBlocked) as raised:
                    self.win32(user32).require_foreground(123)
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(raised.exception.diagnostics["foreground_hwnd"], 456)
        self.assertEqual(stderr.getvalue().count(native_win32.FOREGROUND_RECOVERY_PROMPT), 1)
        self.assertEqual(metrics.counters["foreground_recoveries"], 1)

    def test_session_resampling_names_the_first_failed_precondition(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        win32.process_session_id = lambda _pid: 7
        desktop_checks: list[str] = []

        def input_desktop() -> tuple[str, str]:
            desktop_checks.append("checked")
            return "Default", "Default"

        win32.input_desktop = input_desktop
        win32.wts_state = lambda _session: native_win32.WTS_ACTIVE + 1
        self.assertEqual(win32.interactive_session_blocker().code, "SESSION_NOT_ACTIVE")
        self.assertEqual(desktop_checks, [])

        win32.wts_state = lambda _session: native_win32.WTS_ACTIVE
        self.assertIsNone(win32.interactive_session_blocker())

        def mismatch() -> tuple[str, str]:
            raise runtime.HarnessBlocked("INPUT_DESKTOP_MISMATCH")

        win32.input_desktop = mismatch
        self.assertEqual(win32.interactive_session_blocker().code, "INPUT_DESKTOP_MISMATCH")


if __name__ == "__main__":
    unittest.main()
