"""Editor clipboard copy, replacement, and launch foreground UIA tests."""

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


class EditorAndLaunchOrchestrationTests(unittest.TestCase):
    def test_editor_text_is_copied_by_select_all_and_read_once_it_lands(self) -> None:
        # An empty document copies line-wise as "\n" (nsh-base 0.9.0
        # `editor/commands.rs` `copy`), like a document of one line break: a
        # read cannot tell them apart and reports exactly what was copied.
        for value, copied in (
            ("", "\n"),
            ("ASCII", "ASCII"),
            ("CJK-\u4fdd\u5b58-\U0001f680", "CJK-\u4fdd\u5b58-\U0001f680"),
            ("e\u0301", "e\u0301"),
            ("a\nb", "a\nb"),
        ):
            with self.subTest(value=value):
                win32 = FakeEditorWin32(value)
                harness, editor = editor_harness(win32)
                writes: list[str | None] = []
                harness.write_text_clipboard = writes.append

                self.assertEqual(
                    harness.read_editor_fingerprint(running_app()), runtime.fingerprint_text(copied)
                )
                self.assertEqual(win32.shortcuts, [(73, native_win32.VK_A), (73, native_win32.VK_C)])
                # One read replaces the clipboard with its own sentinel before
                # copying, so a copy that does not land leaves a rejected
                # value; the session restores the user's clipboard once, at
                # the end.
                self.assertEqual(len(writes), 1)
                self.assertIsNotNone(writes[0])
                self.assertNotEqual(writes[0], copied)
                self.assertEqual(win32.clipboard, copied)
                self.assertEqual(editor.focus_count, 1)
                self.assertEqual(editor.value_pattern_count, 0)

    def test_every_editor_read_writes_a_new_clipboard_sentinel(self) -> None:
        win32 = FakeEditorWin32("text")
        harness, _editor = editor_harness(win32)
        writes: list[str | None] = []
        harness.write_text_clipboard = writes.append

        for _ in range(2):
            self.assertEqual(
                harness.read_editor_fingerprint(running_app()), runtime.fingerprint_text("text")
            )

        self.assertEqual(len(writes), 2)
        self.assertIsNotNone(writes[0])
        self.assertNotEqual(writes[0], writes[1])

    def test_a_focus_change_waits_for_the_keymap_frames_before_a_key(self) -> None:
        # The editor binds its keys and the app rebinds Ctrl+Enter as the
        # focus moves; both reach the window a frame later.
        unfocused, _editor = editor_harness(FakeEditorWin32("text"), timeout=1.0)
        unfocused.focus_editor(running_app())
        self.assertEqual(unfocused.win32.frames_waited, [native_win32.FOCUS_SETTLE_FRAMES])

    def test_one_editor_read_queries_ui_automation_once(self) -> None:
        win32 = FakeEditorWin32("text")
        root = FakeRoot([editor_control()])
        harness = native_harness(FreshRootFactory([root]))
        harness.win32 = win32
        harness.read_text_clipboard = win32.read_clipboard
        harness.clipboard_sequence_number = lambda: win32.sequence
        harness.write_text_clipboard = lambda value: setattr(win32, "clipboard", value)
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            for _ in range(2):
                self.assertEqual(
                    harness.read_editor_fingerprint(running_app()), runtime.fingerprint_text("text")
                )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(len(root.find_calls), 2)
        self.assertEqual(metrics.counters["uia_queries"], 2)
        self.assertEqual(metrics.counters["editor_reads"], 2)
        # The second read finds the editor already focused: no second SetFocus.
        self.assertEqual(root.controls[0].focus_count, 1)
        self.assertEqual(win32.foreground, [73, 73])

    def test_an_editor_not_yet_ready_is_read_as_absent(self) -> None:
        win32 = FakeEditorWin32("text")
        hidden = editor_control()
        hidden.visible = False
        harness = native_harness(FreshRootFactory([FakeRoot([hidden])]))
        harness.win32 = win32

        self.assertIsNone(harness.read_editor_fingerprint(running_app()))
        self.assertEqual(win32.shortcuts, [])

    def test_editor_read_is_none_without_an_editor(self) -> None:
        win32 = FakeEditorWin32("text")
        harness = native_harness(FreshRootFactory([FakeRoot()]))
        harness.win32 = win32

        self.assertIsNone(harness.read_editor_fingerprint(running_app()))
        self.assertEqual(win32.shortcuts, [])

    def test_wait_editor_fingerprint_retries_until_the_exact_copy(self) -> None:
        win32 = FakeEditorWin32("after", copies=["before", "after"])
        harness, _editor = editor_harness(win32, timeout=1.0)

        actual, _ = harness.wait_editor_fingerprint(
            running_app(), runtime.fingerprint_text("after"), 1.0
        )

        self.assertEqual(actual, runtime.fingerprint_text("after"))
        self.assertEqual(win32.shortcuts.count((73, native_win32.VK_C)), 2)

    def test_editor_timeouts_distinguish_wrong_and_uncopyable_text(self) -> None:
        wrong, _editor = editor_harness(FakeEditorWin32("wrong"), timeout=0.001)
        with self.assertRaises(runtime.HarnessFailure) as wrong_timeout:
            wrong.wait_editor_fingerprint(running_app(), runtime.fingerprint_text("expected"), 0.001)
        self.assertEqual(wrong_timeout.exception.code, "EDITOR_EXACT_BYTES_TIMEOUT")
        # Only the byte-length relation leaves the harness, never the text.
        self.assertEqual(wrong_timeout.exception.detail, "EditorShorter")

        silent = FakeEditorWin32("UNIQUE-DOCUMENT-CONTENT", copies=[None] * 1000)
        uncopyable, _editor = editor_harness(silent, timeout=0.001)
        with self.assertRaises(runtime.HarnessFailure) as unreadable:
            uncopyable.wait_editor_fingerprint(
                running_app(), runtime.fingerprint_text("expected"), 0.001
            )
        self.assertEqual(unreadable.exception.code, "EDITOR_TEXT_TIMEOUT")
        self.assertEqual(unreadable.exception.detail, "HarnessFailure")
        self.assertNotEqual(silent.clipboard, "UNIQUE-DOCUMENT-CONTENT")

    def test_a_dropped_copy_never_passes_the_awaited_text_left_on_the_clipboard(self) -> None:
        class RelayedWin32(FakeEditorWin32):
            """Every copy is dropped, yet another writer moves the sequence."""

            def send_shortcut(self, hwnd: int, key: int) -> None:
                self.shortcuts.append((hwnd, key))
                if key == native_win32.VK_C:
                    self.sequence += 1

        win32 = RelayedWin32("other")
        win32.clipboard = "awaited"
        harness, _editor = editor_harness(win32, timeout=0.001)
        writes: list[str | None] = []
        write_clipboard = harness.write_text_clipboard

        def record(value: str | None) -> None:
            writes.append(value)
            write_clipboard(value)

        harness.write_text_clipboard = record

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.wait_editor_fingerprint(
                running_app(), runtime.fingerprint_text("awaited"), 0.001
            )

        self.assertEqual(raised.exception.code, "EDITOR_TEXT_TIMEOUT")
        # The awaited text was forgotten first, then replaced by the read's
        # sentinel; neither the stale text nor a copy result passed.
        self.assertIsNotNone(writes[-1])
        self.assertEqual(writes[-1], win32.clipboard)
        self.assertNotEqual(win32.clipboard, "awaited")

    def test_a_stale_cancelled_edit_never_passes_a_copy_that_did_not_land(self) -> None:
        # The review probe for goal-02's Cancel read-back: the clipboard still
        # holds the cancelled edit, Cancel restored the disk version, the
        # app's copy never lands, and another writer moves the sequence. The
        # read must time out, never return the stale text.
        class RelayedWin32(FakeEditorWin32):
            """Every copy is dropped, yet another writer moves the sequence."""

            def send_shortcut(self, hwnd: int, key: int) -> None:
                self.shortcuts.append((hwnd, key))
                if key == native_win32.VK_C:
                    self.sequence += 1

        win32 = RelayedWin32("restored disk version")
        win32.clipboard = "cancelled-edit"
        harness, _editor = editor_harness(win32, timeout=0.001)

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.editor_fingerprint(running_app())

        self.assertEqual(raised.exception.code, "EDITOR_TEXT_TIMEOUT")
        self.assertNotEqual(win32.clipboard, "cancelled-edit")

    def test_forgetting_leaves_a_foreign_clipboard_text_alone(self) -> None:
        win32 = FakeEditorWin32("after")
        harness, _editor = editor_harness(win32, timeout=1.0)
        writes: list[str | None] = []
        harness.write_text_clipboard = writes.append

        actual, _ = harness.wait_editor_fingerprint(
            running_app(), runtime.fingerprint_text("after"), 1.0
        )

        self.assertEqual(actual, runtime.fingerprint_text("after"))
        # The awaited text was not on the clipboard, so forgetting wrote
        # nothing: the only write is the read's own sentinel.
        self.assertEqual(len(writes), 1)
        self.assertIsNotNone(writes[0])

    def stalled_copy_harness(self, copies: list[str | None]) -> tuple[object, FakeEditorWin32, list[float]]:
        win32 = FakeEditorWin32("text", copies=copies)
        harness, _editor = editor_harness(win32, timeout=5.0)
        now = [0.0]
        harness.clock = lambda: now[0]
        harness.sleep = lambda seconds: now.__setitem__(0, now[0] + seconds)
        return harness, win32, now

    def read_counting(self, harness: object) -> tuple[runtime.RunMetrics, object]:
        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            return metrics, harness.read_editor_fingerprint(running_app())
        finally:
            runtime._ACTIVE_METRICS.reset(token)

    def test_a_copy_that_has_not_landed_after_300_ms_is_resent_once(self) -> None:
        harness, win32, now = self.stalled_copy_harness([None, "text"])

        metrics, read = self.read_counting(harness)

        self.assertEqual(read, runtime.fingerprint_text("text"))
        self.assertEqual(
            win32.shortcuts, [(73, native_win32.VK_A), (73, native_win32.VK_C), (73, native_win32.VK_C)]
        )
        self.assertEqual(metrics.counters["copy_resends"], 1)
        self.assertGreaterEqual(now[0], native_app.COPY_RESEND_SECONDS)
        self.assertLess(now[0], native_app.COPY_RESEND_SECONDS + 0.05)

    def test_a_relayed_sequence_move_never_suppresses_the_copy_resend(self) -> None:
        # The review probe: the first copy is lost and the Remote Desktop
        # clipboard relay moves the change count while the sentinel stays.
        # The resend must still be sent, and the read must land the text
        # within the budget.
        class RelayDropsFirstCopy(FakeEditorWin32):
            """The first copy is dropped while the relay moves the sequence."""

            def send_shortcut(self, hwnd: int, key: int) -> None:
                if key == native_win32.VK_C and not self.shortcuts.count((hwnd, native_win32.VK_C)):
                    self.shortcuts.append((hwnd, key))
                    self.sequence += 1
                    return
                super().send_shortcut(hwnd, key)

        win32 = RelayDropsFirstCopy("text")
        harness, _editor = editor_harness(win32, timeout=1.0)
        now = [0.0]
        harness.clock = lambda: now[0]
        harness.sleep = lambda seconds: now.__setitem__(0, now[0] + seconds)

        metrics, read = self.read_counting(harness)

        self.assertEqual(read, runtime.fingerprint_text("text"))
        self.assertEqual(
            win32.shortcuts, [(73, native_win32.VK_A), (73, native_win32.VK_C), (73, native_win32.VK_C)]
        )
        self.assertEqual(metrics.counters["copy_resends"], 1)

    def test_a_prompt_copy_is_never_resent(self) -> None:
        harness, win32, now = self.stalled_copy_harness(["text"])

        metrics, read = self.read_counting(harness)

        self.assertEqual(read, runtime.fingerprint_text("text"))
        self.assertEqual(win32.shortcuts, [(73, native_win32.VK_A), (73, native_win32.VK_C)])
        self.assertEqual(metrics.counters["copy_resends"], 0)
        self.assertEqual(now[0], 0.0)

    def test_a_copy_that_never_lands_is_resent_once_then_times_out(self) -> None:
        harness, win32, now = self.stalled_copy_harness([None] * 10)

        with self.assertRaises(runtime.HarnessFailure) as raised:
            self.read_counting(harness)

        self.assertEqual(raised.exception.code, "EDITOR_COPY_TIMEOUT")
        self.assertEqual(win32.shortcuts.count((73, native_win32.VK_C)), 2)
        self.assertGreaterEqual(now[0], 5.0)

    def test_replace_editor_types_over_select_all_and_verifies_the_copy(self) -> None:
        value = "CJK-\u4fdd\u5b58-\U0001f680"
        win32 = FakeEditorWin32("before")
        harness, editor = editor_harness(win32)

        self.assertEqual(harness.replace_editor(running_app(), value), runtime.fingerprint_text(value))
        self.assertEqual(win32.shortcuts, [(73, native_win32.VK_A), (73, native_win32.VK_A), (73, native_win32.VK_C)])
        self.assertEqual(win32.unicode_writes, [(73, value)])
        self.assertEqual(editor.click_count, 0)

    def test_replace_editor_clears_nonempty_value_with_backspace(self) -> None:
        win32 = FakeEditorWin32("before")
        harness, _editor = editor_harness(win32)

        self.assertEqual(harness.replace_editor(running_app(), ""), runtime.fingerprint_text(""))
        self.assertEqual(win32.document, "")
        self.assertEqual(win32.keys, [(73, native_win32.VK_BACK)])
        self.assertEqual(win32.unicode_writes, [])

    def test_click_control_never_retries_a_failed_input(self) -> None:
        control = FakeControl(
            HARNESS.TAB_CLOSE_AUTOMATION_ID,
            "Button",
            click_error=RuntimeError("UNIQUE-DOCUMENT-CONTENT"),
        )
        harness = object.__new__(HARNESS.Goal02Harness)

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.click_control(
                FakeUIAWrapper(FakeElementInfo(control)), "EDITOR_POINTER_FOCUS_FAILED"
            )

        self.assertEqual(raised.exception.code, "EDITOR_POINTER_FOCUS_FAILED")
        self.assertEqual(raised.exception.detail, "RuntimeError")
        self.assertEqual(control.click_count, 1)

    def test_launch_uses_the_configured_foreground_timeout(self) -> None:
        events: list[tuple[object, ...]] = []
        context = runtime.SecurityContext(1, 0x2000, "medium")

        class FakeProcess:
            pid = 91

            def start(self):
                events.append(("start",))

            def poll(self):
                return None

        class FakeWindow:
            handle = 73

            def wait(self, state, timeout):
                events.append(("wait", state, timeout))

        class FakeApplication:
            def __init__(self, backend):
                events.append(("backend", backend))

            def connect(self, process, timeout):
                events.append(("connect", process, timeout))
                return self

            def top_window(self):
                return FakeWindow()

        class FakeWin32:
            def security_context(self, pid):
                events.append(("context", pid))
                return context

            def require_foreground(self, hwnd, timeout):
                events.append(("foreground", hwnd, timeout))

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            data = root / "data"
            config = root / "config"
            workspace = root / "workspace"
            stderr = root / "stderr.log"
            for directory in (data, config, workspace):
                directory.mkdir()
            process = FakeProcess()
            harness = native_app.NativeHarness(
                root / "markturbo.exe",
                root,
                3.5,
                FakeWin32(),
                FakeApplication,
                object,
                object,
                object,
                object,
                context,
            )
            with mock.patch.object(native_app, "OwnedProcess", return_value=process) as owned:
                app = harness.launch_app(None, data, config, workspace, stderr)

        self.assertEqual(app.spec.args, (str(root / "markturbo.exe"),))
        self.assertEqual(events[0], ("start",))
        self.assertEqual(events[-1], ("foreground", 73, native_win32.FOREGROUND_TIMEOUT_SECONDS))
        owned.assert_called_once_with(harness.win32, app.spec)

    def test_launch_clicks_the_title_row_before_retrying_foreground(self) -> None:
        events: list[tuple[object, ...]] = []
        context = runtime.SecurityContext(1, 0x2000, "medium")

        class FakeProcess:
            pid = 91

            def start(self):
                events.append(("start",))

            def poll(self):
                return None

        class FakeBounds:
            def width(self):
                return 800

            def height(self):
                return 600

        class FakeWindow:
            handle = 73

            def wait(self, state, timeout):
                events.append(("wait", state, timeout))

            def rectangle(self):
                return FakeBounds()

            def click_input(self, coords):
                events.append(("click", coords))

        class FakeApplication:
            def __init__(self, backend):
                events.append(("backend", backend))

            def connect(self, process, timeout):
                events.append(("connect", process, timeout))
                return self

            def top_window(self):
                return FakeWindow()

        class FakeWin32:
            def __init__(self) -> None:
                self.calls = 0

            def security_context(self, pid):
                return context

            def require_foreground(self, hwnd, timeout):
                self.calls += 1
                events.append(("foreground", hwnd, timeout))
                if self.calls == 1:
                    raise runtime.HarnessBlocked("FOREGROUND_PERMISSION_DENIED")

        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            data = root / "data"
            config = root / "config"
            workspace = root / "workspace"
            stderr = root / "stderr.log"
            for directory in (data, config, workspace):
                directory.mkdir()
            process = FakeProcess()
            harness = native_app.NativeHarness(
                root / "markturbo.exe",
                root,
                3.5,
                FakeWin32(),
                FakeApplication,
                object,
                object,
                object,
                object,
                context,
            )
            with mock.patch.object(native_app, "OwnedProcess", return_value=process):
                harness.launch_app(None, data, config, workspace, stderr)

        self.assertEqual(events[0], ("start",))
        self.assertEqual(
            [event for event in events if event[0] in {"foreground", "click"}],
            [
                ("foreground", 73, native_win32.FOREGROUND_TIMEOUT_SECONDS),
                ("click", native_app.TITLE_ROW_CLICK_POINT),
                ("foreground", 73, native_win32.FOREGROUND_TIMEOUT_SECONDS),
            ],
        )
        # Inside the title row's left padding (84 x 32 px at 100 %), whatever
        # the window's size: never the centre, where a Welcome button sits.
        x, y = native_app.TITLE_ROW_CLICK_POINT
        self.assertTrue(0 < x < 84 and 0 < y < 32)




if __name__ == "__main__":
    unittest.main()
