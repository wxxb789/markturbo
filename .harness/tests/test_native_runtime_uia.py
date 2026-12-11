"""The shared native runtime's UIA, focus and input paths, against fakes."""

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


class SessionIntegrityAndOutcomeTests(unittest.TestCase):
    def test_requires_same_session_and_integrity(self) -> None:
        parent = runtime.SecurityContext(3, 0x2000, "medium")

        self.assertIsNone(
            runtime.security_context_failure(parent, runtime.SecurityContext(3, 0x2000, "medium"))
        )
        self.assertEqual(
            runtime.security_context_failure(parent, runtime.SecurityContext(4, 0x2000, "medium")),
            "PROCESS_SESSION_MISMATCH",
        )
        self.assertEqual(
            runtime.security_context_failure(parent, runtime.SecurityContext(3, 0x3000, "high")),
            "PROCESS_INTEGRITY_MISMATCH",
        )

    def test_parses_blocked_outcome_without_accepting_free_form_text(self) -> None:
        self.assertEqual(
            runtime.parse_outcome_line("BLOCKED: INPUT_DESKTOP_LOCKED"),
            ("BLOCKED", "INPUT_DESKTOP_LOCKED"),
        )
        with self.assertRaisesRegex(ValueError, "invalid harness outcome"):
            runtime.parse_outcome_line("BLOCKED: secret document contents")

    def test_product_timeout_is_fail_not_blocked(self) -> None:
        with self.assertRaises(runtime.HarnessFailure) as raised:
            runtime.wait_until(lambda: False, 0.001, "PRODUCT_TIMEOUT", interval=0.0)

        self.assertEqual(raised.exception.code, "PRODUCT_TIMEOUT")
        self.assertNotIsInstance(raised.exception, runtime.HarnessBlocked)

    def test_preflight_failure_and_prerequisite_block_have_distinct_exit_codes(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        exe = Path(temporary.name) / "markturbo.exe"
        exe.write_bytes(b"candidate")
        args = HARNESS.parse_args(["--exe", str(exe), "--expect-exe-sha256", HASH])

        def fail(*_args: object) -> object:
            raise runtime.HarnessFailure("WINDOWS_11_REQUIRED")

        def block(*_args: object) -> object:
            raise runtime.HarnessBlocked("INPUT_DESKTOP_LOCKED")

        with mock.patch.dict(HARNESS.__dict__, {"preflight": fail}):
            fail_code, fail_evidence, fail_reason = native_lifecycle.run_native_acceptance(
                args, HARNESS.native_run_plan()
            )
        with mock.patch.dict(HARNESS.__dict__, {"preflight": block}):
            block_code, block_evidence, _ = native_lifecycle.run_native_acceptance(
                args, HARNESS.native_run_plan()
            )

        self.assertEqual((fail_code, fail_evidence["status"]), (runtime.RunOutcome.FAIL, "FAIL"))
        self.assertEqual((block_code, block_evidence["status"]), (runtime.RunOutcome.BLOCKED, "BLOCKED"))
        self.assertEqual(fail_reason, "WINDOWS_11_REQUIRED")
        HARNESS.validate_evidence(fail_evidence)
        HARNESS.validate_evidence(block_evidence)

    def test_foreground_failure_exposes_only_content_free_diagnostics(self) -> None:
        class FakeUser32:
            def IsIconic(self, _hwnd):
                return 1

            def ShowWindow(self, _hwnd, _command):
                return 1

            def BringWindowToTop(self, _hwnd):
                return 0

            def SetForegroundWindow(self, _hwnd):
                return 0

            def GetForegroundWindow(self):
                return 456

        win32 = object.__new__(native_win32.Win32)
        win32.user32 = FakeUser32()
        win32.send_inputs = lambda _inputs: None
        win32.interactive_session_blocker = lambda: None

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            win32.require_foreground(123, timeout=0.0)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertEqual(
            raised.exception.diagnostics,
            {
                "requested_hwnd": 123,
                "foreground_hwnd": 456,
                "show_window_return": True,
                "bring_to_top_return": False,
                "set_foreground_return": False,
                "foreground_attempts": 0,
            },
        )

    def test_foreground_activation_retries_until_the_window_is_ready(self) -> None:
        class FakeUser32:
            def __init__(self) -> None:
                self.foreground = 0
                self.set_calls = 0

            def IsIconic(self, _hwnd):
                return 0

            def ShowWindow(self, _hwnd, _command):
                return 1

            def BringWindowToTop(self, _hwnd):
                return 1

            def SetForegroundWindow(self, hwnd):
                self.set_calls += 1
                if self.set_calls == 2:
                    self.foreground = hwnd
                return self.foreground == hwnd

            def GetForegroundWindow(self):
                return self.foreground

        user32 = FakeUser32()
        win32 = object.__new__(native_win32.Win32)
        win32.user32 = user32
        win32.send_inputs = lambda _inputs: None

        win32.require_foreground(123, timeout=0.2)

        self.assertEqual(user32.foreground, 123)
        self.assertEqual(user32.set_calls, 2)

    def test_foreground_activation_uses_one_alt_unlock_before_rechecking(self) -> None:
        class FakeUser32:
            def __init__(self) -> None:
                self.foreground = 0
                self.alt_sent = False

            def IsIconic(self, _hwnd):
                return 0

            def ShowWindow(self, _hwnd, _command):
                return 1

            def BringWindowToTop(self, _hwnd):
                return 1

            def SetForegroundWindow(self, hwnd):
                if self.alt_sent:
                    self.foreground = hwnd
                return self.foreground == hwnd

            def GetForegroundWindow(self):
                return self.foreground

        user32 = FakeUser32()
        sent: list[list[native_win32.INPUT]] = []
        win32 = object.__new__(native_win32.Win32)
        win32.user32 = user32

        def send_inputs(inputs):
            sent.append(inputs)
            user32.alt_sent = True

        win32.send_inputs = send_inputs

        win32.require_foreground(123, timeout=0.0)

        self.assertEqual(len(sent), 1)
        self.assertEqual([item.ki.wVk for item in sent[0]], [native_win32.VK_MENU, native_win32.VK_MENU])
        self.assertEqual(
            [item.ki.dwFlags for item in sent[0]],
            [0, native_win32.KEYEVENTF_KEYUP],
        )
        self.assertEqual(user32.foreground, 123)


class ShortcutBatchTests(unittest.TestCase):
    def test_select_all_and_copy_go_out_as_one_input_batch_with_ctrl_held(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        foreground: list[int] = []
        batches: list[list[native_win32.INPUT]] = []
        win32.require_foreground = foreground.append
        win32.send_inputs = batches.append

        win32.send_shortcuts(73, (native_win32.VK_A, native_win32.VK_C))

        self.assertEqual(foreground, [73])
        self.assertEqual(len(batches), 1)
        self.assertEqual(
            [(item.ki.wVk, item.ki.dwFlags) for item in batches[0]],
            [
                (native_win32.VK_CONTROL, 0),
                (native_win32.VK_A, 0),
                (native_win32.VK_A, native_win32.KEYEVENTF_KEYUP),
                (native_win32.VK_C, 0),
                (native_win32.VK_C, native_win32.KEYEVENTF_KEYUP),
                (native_win32.VK_CONTROL, native_win32.KEYEVENTF_KEYUP),
            ],
        )


class FocusUser32:
    def __init__(self) -> None:
        self.focus = 73
        self.foreground = 73

    def GetForegroundWindow(self):
        return self.foreground

    def GetGUIThreadInfo(self, thread, pointer):
        assert thread == 0
        info = ctypes.cast(pointer, ctypes.POINTER(native_win32.GUITHREADINFO)).contents
        assert info.cbSize == ctypes.sizeof(native_win32.GUITHREADINFO)
        info.hwndFocus = self.focus
        return True


class NativeFocusTests(unittest.TestCase):
    def test_focus_query_does_not_accept_another_foreground_or_unreadable_state(self):
        win32 = object.__new__(native_win32.Win32)
        os = FocusUser32()
        win32.user32 = os
        self.assertEqual(win32.foreground_focus(73), 73)
        os.foreground = 99
        self.assertEqual(win32.foreground_focus(73), 0)
        os.foreground = 73
        os.GetGUIThreadInfo = lambda *_args: False
        with self.assertRaisesRegex(runtime.HarnessFailure, "NATIVE_FOCUS_QUERY_FAILED"):
            win32.foreground_focus(73)


class SelectorAndOrchestrationTests(unittest.TestCase):
    def test_source_layout_waits_for_the_editor_without_pressing_edit_again(self) -> None:
        for name in ("View: Edit — switch to Split", "视图：编辑 — 切换到分栏"):
            with self.subTest(name=name):
                view = FakeControl("title-view", "Button", name=name)
                harness = native_harness(FreshRootFactory([FakeRoot([editor_control(), view])]))

                harness.activate_source_layout(running_app())

                self.assertEqual(view.invoke_count, 0)

    def test_source_layout_cycles_split_through_preview_even_if_the_editor_is_mounted(self) -> None:
        view = FakeControl("title-view", "Button", name="View: Split — switch to Preview")
        editor = editor_control()
        root = FakeRoot([view, editor])
        harness = native_harness(FreshRootFactory([root]), timeout=0.05)
        original = FakeUIAWrapper.invoke

        def invoke(wrapper: FakeUIAWrapper) -> None:
            original(wrapper)
            if view.invoke_count == 1:
                view.name = "View: Preview — switch to Edit"
                editor.visible = False
            else:
                view.name = "View: Edit — switch to Split"
                editor.visible = True

        with mock.patch.object(FakeUIAWrapper, "invoke", invoke):
            harness.activate_source_layout(running_app())

        self.assertEqual(view.invoke_count, 2)
        self.assertEqual(harness.view_button_name(running_app()), "View: Edit — switch to Split")

    def test_stalled_view_press_times_out_without_pressing_twice(self) -> None:
        view = FakeControl("title-view", "Button", name="View: Edit — switch to Split")
        harness = native_harness(FreshRootFactory([FakeRoot([view])]), timeout=0.001)

        with self.assertRaisesRegex(runtime.HarnessFailure, "TITLE_VIEW_UIA_TIMEOUT"):
            harness.view_command(running_app(), "Split")

        self.assertEqual(view.invoke_count, 1)

    def test_view_command_gives_up_after_three_presses_on_an_incomplete_cycle(self) -> None:
        view = FakeControl("title-view", "Button", name="View: Edit — switch to Split")
        harness = native_harness(FreshRootFactory([FakeRoot([view])]))
        original = FakeUIAWrapper.invoke

        def invoke(wrapper: FakeUIAWrapper) -> None:
            original(wrapper)
            view.name = (
                "View: Split — switch to Preview" if view.invoke_count % 2
                else "View: Edit — switch to Split"
            )

        with (
            mock.patch.object(FakeUIAWrapper, "invoke", invoke),
            self.assertRaisesRegex(runtime.HarnessFailure, "TITLE_VIEW_UIA_CONTRACT_MISMATCH"),
        ):
            harness.view_command(running_app(), "Preview")

        self.assertEqual(view.invoke_count, 3)

    def test_compatibility_is_read_from_toggle_and_pressed_only_on_a_difference(self) -> None:
        anchor = FakeControl(selectors.MENU_BUTTON_AUTOMATION_ID, "Button")
        switch = FakeControl("title-menu-web", "Button", enabled=False)
        toggle = switch.toggle_pattern = mock.Mock(CurrentToggleState=0)
        harness = native_harness(FreshRootFactory([FakeRoot([anchor, switch])]))
        harness.win32 = mock.Mock()
        app = running_app()
        original = FakeUIAWrapper.invoke

        def invoke(wrapper: FakeUIAWrapper) -> None:
            original(wrapper)
            self.assertIs(wrapper.control, anchor)
            switch.enabled = True

        def toggle_switch() -> None:
            self.assertTrue(switch.enabled)
            toggle.CurrentToggleState = 1 - toggle.CurrentToggleState
            switch.enabled = False

        toggle.Toggle.side_effect = toggle_switch
        harness.win32.send_key.side_effect = lambda *_args: setattr(switch, "enabled", False)
        with mock.patch.object(FakeUIAWrapper, "invoke", invoke):
            self.assertFalse(harness.compatibility_state(app))
            harness.set_compatibility(app, True)
            harness.set_compatibility(app, True)
            toggle.Toggle.assert_called_once_with()
            self.assertTrue(harness.compatibility_state(app))
            harness.set_compatibility(app, False)
            self.assertFalse(harness.compatibility_state(app))

        self.assertEqual(toggle.Toggle.call_count, 2)
        self.assertEqual(switch.invoke_count, 0)
        self.assertEqual(harness.win32.send_key.call_args_list, [mock.call(73, native_win32.VK_ESCAPE)] * 4)

    def test_sidebar_open_sends_ctrl_b_once_only_if_the_panel_is_absent(self) -> None:
        root = FakeRoot()
        panel = FakeControl("sidebar-panel", "Group")
        harness = native_harness(FreshRootFactory([root]))
        harness.win32 = mock.Mock()
        harness.win32.send_shortcuts.side_effect = lambda *_args: root.controls.append(panel)
        app = running_app()

        self.assertTrue(harness.sidebar_collapsed(app))
        harness.ensure_sidebar_open(app)
        self.assertFalse(harness.sidebar_collapsed(app))
        harness.ensure_sidebar_open(app)

        harness.win32.send_shortcuts.assert_called_once_with(73, (native_win32.VK_B,))

    def test_sidebar_open_times_out_without_repeating_ctrl_b(self) -> None:
        harness = native_harness(FreshRootFactory([FakeRoot()]), timeout=0.001)
        harness.win32 = mock.Mock()

        with self.assertRaisesRegex(runtime.HarnessFailure, "SIDEBAR_PANEL_UIA_TIMEOUT"):
            harness.ensure_sidebar_open(running_app())

        harness.win32.send_shortcuts.assert_called_once_with(73, (native_win32.VK_B,))

    def test_pointer_close_hovers_the_named_sidebar_row_before_clicking_its_close(self) -> None:
        for row_id in ("sidebar-file", "sidebar-outside-row"):
            with self.subTest(row_id=row_id):
                row = FakeControl(row_id, "Button", name="note.md", bounds=(20, 40, 100, 60))
                close = FakeControl("rail-close", "Button", name="Close note.md", visible=False)
                wrong = FakeControl("rail-close", "Button", name="Close other.md")
                strip = FakeControl("rail-file-row", "Button", name="note.md")
                root = FakeRoot([wrong, strip])
                harness = native_harness(FreshRootFactory([root]))
                harness.win32 = mock.Mock()
                harness.win32.send_shortcuts.side_effect = lambda *_args: root.controls.extend(
                    [FakeControl("sidebar-panel", "Group"), row, close]
                )
                harness.win32.move_cursor.side_effect = lambda *_args: setattr(close, "visible", True)

                harness.close_tab_by_pointer(running_app(), "note.md")

                self.assertEqual(harness.win32.mock_calls, [
                    mock.call.send_shortcuts(73, (native_win32.VK_B,)), mock.call.move_cursor(60, 50),
                ])
                self.assertEqual((close.click_count, close.invoke_count, wrong.click_count), (1, 0, 0))

    def test_menu_command_reuses_an_open_menu(self) -> None:
        anchor = FakeControl(selectors.MENU_BUTTON_AUTOMATION_ID, "Button")
        save = FakeControl(selectors.MENU_SAVE_AUTOMATION_ID, "Button")
        harness = native_harness(FreshRootFactory([FakeRoot([anchor, save])]))

        harness.save_via_menu(running_app())

        self.assertEqual((anchor.invoke_count, save.invoke_count, save.click_count), (0, 1, 0))

    def guard_root(self) -> tuple[FakeRoot, dict[str, FakeControl], FakeControl]:
        buttons = {
            decision: FakeControl(
                selectors.GUARD_BUTTON_AUTOMATION_IDS[decision], "Button", name=name
            )
            for decision, name in native_app.GUARD_BUTTON_NAMES.items()
        }
        title_save = FakeControl("title-save", "Button", name="Save")
        heading = FakeControl("", "Text", name=native_app.GUARD_HEADING)
        return FakeRoot([title_save, heading, *buttons.values()]), buttons, title_save

    def test_guard_card_finds_its_buttons_by_their_own_ids(self) -> None:
        root, buttons, title_save = self.guard_root()
        harness = native_harness(FreshRootFactory([root]))

        found = harness.lifecycle_dialog(running_app())
        harness.click_lifecycle_decision(running_app(), "Discard")

        self.assertEqual(set(found), {"Save", "Discard", "Cancel"})
        self.assertEqual(buttons["Discard"].click_count, 1)
        self.assertEqual(buttons["Save"].click_count, 0)
        self.assertEqual(title_save.click_count, 0)

    def test_guard_card_requires_its_heading_and_a_running_process(self) -> None:
        root, _buttons, _title_save = self.guard_root()
        root.controls = [control for control in root.controls if control.control_type != "Text"]
        missing = native_harness(FreshRootFactory([root]), timeout=0.001)
        with self.assertRaises(runtime.HarnessFailure) as timeout:
            missing.lifecycle_dialog(running_app())
        self.assertEqual(timeout.exception.code, "GUARD_CARD_UIA_TIMEOUT")

        exited = native_harness(FreshRootFactory([self.guard_root()[0]]))
        with self.assertRaises(runtime.HarnessFailure) as closed:
            exited.lifecycle_dialog(running_app(exited=True))
        self.assertEqual(closed.exception.code, "PROCESS_EXITED_BEFORE_GUARD")

    def test_guard_card_rejects_two_buttons_with_one_decision(self) -> None:
        root, _buttons, _title_save = self.guard_root()
        root.controls.append(FakeControl("guard-cancel", "Button", name="Cancel"))
        harness = native_harness(FreshRootFactory([root]))
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.lifecycle_dialog(running_app())
        self.assertEqual(raised.exception.code, "GUARD_BUTTON_UIA_CONTRACT_MISMATCH")

    def quit_guard_root(self) -> tuple[FakeRoot, dict[str, FakeControl]]:
        buttons = {
            decision: FakeControl(
                selectors.QUIT_GUARD_BUTTON_AUTOMATION_IDS[decision], "Button", name=name
            )
            for decision, name in native_app.QUIT_GUARD_BUTTON_NAMES.items()
        }
        heading = FakeControl("", "Text", name=native_app.QUIT_GUARD_HEADING)
        return FakeRoot([heading, *buttons.values()]), buttons

    def test_quit_guard_card_is_read_by_its_own_heading_and_save_all(self) -> None:
        root, buttons = self.quit_guard_root()
        harness = native_harness(FreshRootFactory([root]))

        found = harness.quit_dialog(running_app())
        harness.click_quit_decision(running_app(), "Save")

        self.assertEqual(found["Save"].element_info.name, "Save all")
        self.assertEqual(buttons["Save"].click_count, 1)

    def test_the_quit_guard_is_not_the_close_tab_guard(self) -> None:
        # A window close raises `GuardKind::QuitApp`: the close-tab card's
        # heading and Save label do not match, so the tab lookup must time out.
        buttons = {
            decision: FakeControl(
                selectors.GUARD_BUTTON_AUTOMATION_IDS[decision], "Button", name=name
            )
            for decision, name in native_app.GUARD_BUTTON_NAMES.items()
        }
        root = FakeRoot(
            [FakeControl("", "Text", name=native_app.GUARD_HEADING), *buttons.values()]
        )
        harness = native_harness(FreshRootFactory([root]), timeout=0.001)
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.quit_dialog(running_app())
        self.assertEqual(raised.exception.code, "GUARD_CARD_UIA_TIMEOUT")

    def test_hold_control_presses_the_pointer_at_the_control_centre(self) -> None:
        control = FakeControl("consent-send", "Button", bounds=(100, 40, 264, 76))
        harness = native_harness(FreshRootFactory([FakeRoot([control])]))
        harness.win32 = mock.Mock()

        harness.hold_control(
            running_app(), FakeUIAWrapper(FakeElementInfo(control)), 1.8, "HOLD_FAILED"
        )

        harness.win32.press_and_hold.assert_called_once_with(73, 182, 58, 1.8)
        self.assertEqual((control.click_count, control.invoke_count), (0, 0))

    def test_aim_control_moves_the_pointer_without_pressing(self) -> None:
        control = FakeControl("guard-overwrite", "Button", bounds=(100, 40, 264, 76))
        harness = native_harness(FreshRootFactory([FakeRoot([control])]))
        harness.win32 = mock.Mock()

        harness.aim_control(
            running_app(), FakeUIAWrapper(FakeElementInfo(control)), "AIM_FAILED"
        )

        harness.win32.move_cursor.assert_called_once_with(182, 58)
        harness.win32.require_foreground.assert_called_once_with(
            73, native_win32.FOREGROUND_TIMEOUT_SECONDS
        )
        harness.win32.press_and_hold.assert_not_called()
        harness.win32.send_inputs.assert_not_called()
        self.assertEqual((control.click_count, control.invoke_count), (0, 0))

    def test_click_aimed_control_samples_after_the_foreground_and_before_the_press(self) -> None:
        harness = native_harness(FreshRootFactory([FakeRoot()]))
        events: list[str] = []
        harness.win32 = mock.Mock()
        harness.win32.require_foreground.side_effect = lambda *_args: events.append("foreground")
        harness.win32.send_inputs.side_effect = lambda *_args: events.append("press")

        harness.click_aimed_control(
            running_app(), "AIM_CLICK_FAILED", lambda: events.append("sample")
        )

        self.assertEqual(events, ["foreground", "sample", "press"])
        harness.win32.require_foreground.assert_called_once_with(
            73, native_win32.FOREGROUND_TIMEOUT_SECONDS
        )
        harness.win32.move_cursor.assert_not_called()
        (inputs,) = harness.win32.send_inputs.call_args.args
        self.assertEqual(
            [item.mi.dwFlags for item in inputs],
            [native_win32.MOUSEEVENTF_LEFTDOWN, native_win32.MOUSEEVENTF_LEFTUP],
        )

    def test_wait_name_retries_a_query_that_fails_while_the_ui_rebuilds(self) -> None:
        harness = native_harness(FreshRootFactory([FakeRoot()]), timeout=1.0)
        harness.controls_by_name = mock.Mock(
            side_effect=[RuntimeError("element gone"), [], [object()]]
        )

        harness.wait_name(running_app(), "0 of 2 decided", "Text", "PROPOSAL_TIMEOUT")

        self.assertEqual(harness.controls_by_name.call_count, 3)

        harness.controls_by_name = mock.Mock(side_effect=RuntimeError("element gone"))
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.wait_name(running_app(), "0 of 2 decided", "Text", "PROPOSAL_TIMEOUT", 0.1)
        self.assertEqual(
            (raised.exception.code, raised.exception.detail), ("PROPOSAL_TIMEOUT", "RuntimeError")
        )

    def test_a_file_wait_reports_only_how_the_bytes_differ(self) -> None:
        harness = native_harness(FreshRootFactory([FakeRoot()]), timeout=0.05)
        expected = runtime.fingerprint_bytes(b"expected bytes")
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "document.md"
            for content, relation in (
                (None, "FileUnreadable"),
                (b"short", "FileShorter"),
                (b"expected bytes and more", "FileLonger"),
                (b"EXPECTED BYTES", "FileSameLength"),
            ):
                with self.subTest(relation=relation):
                    if content is not None:
                        path.write_bytes(content)
                    with self.assertRaises(runtime.HarnessFailure) as raised:
                        harness.wait_file(path, expected, "DESTINATION_TIMEOUT")
                    self.assertEqual(
                        (raised.exception.code, raised.exception.detail),
                        ("DESTINATION_TIMEOUT", relation),
                    )

    def test_a_file_wait_hashes_the_file_every_100_ms(self) -> None:
        harness = native_harness(FreshRootFactory([FakeRoot()]), timeout=1.0)
        now = [0.0]
        sleeps: list[float] = []
        hashes: list[int] = []

        def sleep(seconds: float) -> None:
            sleeps.append(seconds)
            now[0] += seconds

        harness.clock = lambda: now[0]
        harness.sleep = sleep
        expected = runtime.fingerprint_bytes(b"saved")

        def sha256_file(_path: Path) -> runtime.Fingerprint:
            hashes.append(1)
            return expected if len(hashes) == 3 else runtime.fingerprint_bytes(b"old")

        with mock.patch.object(native_app, "sha256_file", sha256_file):
            self.assertEqual(harness.wait_file(Path("document.md"), expected, "SAVE_TIMEOUT"), expected)

        self.assertEqual(sleeps, [0.1, 0.1])
        self.assertEqual(len(hashes), 3)

    def test_hold_control_waits_for_a_gliding_control_to_settle(self) -> None:
        rectangles = [
            mock.Mock(left=0, right=164, top=0, bottom=36),
            mock.Mock(left=60, right=224, top=20, bottom=56),
            mock.Mock(left=100, right=264, top=40, bottom=76),
        ]
        control = mock.Mock()
        control.rectangle.side_effect = rectangles + [rectangles[-1]] * 10
        harness = native_harness(FreshRootFactory([FakeRoot()]), timeout=1.0)
        harness.win32 = mock.Mock()

        harness.hold_control(running_app(), control, 1.8, "HOLD_FAILED")

        harness.win32.press_and_hold.assert_called_once_with(73, 182, 58, 1.8)

    def test_find_control_refreshes_root_after_a_stale_lookup(self) -> None:
        stale = FakeRoot()
        current_control = FakeControl(selectors.TAB_CLOSE_AUTOMATION_ID, "Edit")
        current = FakeRoot([current_control])
        factory = FreshRootFactory([stale, current])
        harness = native_harness(factory)

        control = harness.find_control(
            running_app(),
            selectors.TAB_CLOSE_AUTOMATION_ID,
            "Edit",
            "SOURCE_EDITOR_UIA_TIMEOUT",
            "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
        )

        self.assertIs(control, factory.wrappers[0])
        self.assertGreaterEqual(factory.calls, 2)
        self.assertEqual(factory.handles, [73] * factory.calls)
        self.assertIs(factory.wrappers[0].element_info.element, current_control)

    def test_find_control_uses_target_specific_timeout_without_label_fallback(self) -> None:
        root = FakeRoot([FakeControl("other-id", "Edit")])
        harness = native_harness(FreshRootFactory([root]), timeout=0.001)

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.find_control(
                running_app(),
                selectors.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "SOURCE_EDITOR_UIA_TIMEOUT",
                "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
            )

        self.assertEqual(raised.exception.code, "SOURCE_EDITOR_UIA_TIMEOUT")
        self.assertEqual(
            root.find_calls[0],
            ("descendants", ("automation-id", selectors.TAB_CLOSE_AUTOMATION_ID)),
        )

    def test_find_control_fails_immediately_on_id_or_type_mismatch(self) -> None:
        mismatched = FakeRoot([FakeControl(selectors.TAB_CLOSE_AUTOMATION_ID, "Button")])
        factory = FreshRootFactory([mismatched])
        harness = native_harness(factory)

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.find_control(
                running_app(),
                selectors.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "SOURCE_EDITOR_UIA_TIMEOUT",
                "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
            )

        self.assertEqual(raised.exception.code, "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH")
        self.assertEqual(factory.wrappers, [])

    def test_find_control_retries_raw_property_fault_before_wrapper_construction(self) -> None:
        secret = "UNIQUE-DOCUMENT-CONTENT"
        stale = FakeRoot(
            [
                FakeControl(
                    selectors.TAB_CLOSE_AUTOMATION_ID,
                    "Edit",
                    property_error=RuntimeError(secret),
                )
            ]
        )
        current_control = FakeControl(selectors.TAB_CLOSE_AUTOMATION_ID, "Edit")
        factory = FreshRootFactory([stale, FakeRoot([current_control])])
        harness = native_harness(factory)

        control = harness.find_control(
            running_app(),
            selectors.TAB_CLOSE_AUTOMATION_ID,
            "Edit",
            "SOURCE_EDITOR_UIA_TIMEOUT",
            "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
        )

        self.assertIs(control, factory.wrappers[0])
        self.assertEqual(factory.calls, 2)
        self.assertNotIn(secret, control.element_info.automation_id)

    def test_find_control_retries_post_wrapper_missing_metadata(self) -> None:
        stale = FakeRoot(
            [
                FakeControl(
                    HARNESS.TAB_CLOSE_AUTOMATION_ID,
                    "Edit",
                    wrapper_automation_id=None,
                )
            ]
        )
        fresh_control = FakeControl(HARNESS.TAB_CLOSE_AUTOMATION_ID, "Edit")
        factory = FreshRootFactory([stale, FakeRoot([fresh_control])])
        harness = native_harness(factory)

        control = harness.find_control(
            running_app(),
            HARNESS.TAB_CLOSE_AUTOMATION_ID,
            "Edit",
            "SOURCE_EDITOR_UIA_TIMEOUT",
            "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
        )

        self.assertIs(control, factory.wrappers[-1])
        self.assertEqual(factory.calls, 2)
        self.assertIs(factory.wrappers[-1].element_info.element, fresh_control)

    def test_find_control_retries_hidden_and_disabled_controls_until_ready(self) -> None:
        hidden = FakeRoot([FakeControl(HARNESS.TAB_CLOSE_AUTOMATION_ID, "Edit", visible=False)])
        disabled = FakeRoot([FakeControl(HARNESS.TAB_CLOSE_AUTOMATION_ID, "Edit", enabled=False)])
        ready_control = FakeControl(HARNESS.TAB_CLOSE_AUTOMATION_ID, "Edit")
        ready = FakeRoot([ready_control])
        factory = FreshRootFactory([hidden, disabled, ready])
        harness = native_harness(factory)

        elapsed = [0.0]

        def advance(seconds: float) -> None:
            elapsed[0] += seconds

        with (
            mock.patch.object(time, "perf_counter", side_effect=lambda: elapsed[0]),
            mock.patch.object(time, "sleep", side_effect=advance),
        ):
            control = harness.find_control(
                running_app(),
                HARNESS.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "SOURCE_EDITOR_UIA_TIMEOUT",
                "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
            )

        self.assertIs(control, factory.wrappers[-1])
        self.assertEqual(factory.calls, 3)
        self.assertIs(factory.wrappers[-1].element_info.element, ready_control)

    def test_raw_findall_and_getelement_errors_fail_closed_without_text(self) -> None:
        secret = "UNIQUE-DOCUMENT-CONTENT"
        roots = (
            FakeRoot(find_error=RuntimeError(secret)),
            FakeRoot([FakeControl(HARNESS.TAB_CLOSE_AUTOMATION_ID, "Edit")], get_error=RuntimeError(secret)),
        )
        for root in roots:
            with self.subTest(root=root), self.assertRaises(runtime.HarnessFailure) as raised:
                native_harness(FreshRootFactory([root]), timeout=0.001).find_control(
                    running_app(),
                    HARNESS.TAB_CLOSE_AUTOMATION_ID,
                    "Edit",
                    "SOURCE_EDITOR_UIA_TIMEOUT",
                    "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
                )
            self.assertEqual(raised.exception.code, "SOURCE_EDITOR_UIA_TIMEOUT")
            self.assertEqual(raised.exception.detail, "RuntimeError")
            self.assertNotIn(secret, raised.exception.detail)

    def test_control_absent_does_not_treat_query_errors_as_absence(self) -> None:
        secret = "UNIQUE-DOCUMENT-CONTENT"
        harness = native_harness(
            FreshRootFactory([FakeRoot(find_error=RuntimeError(secret))])
        )

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.control_absent(
                running_app(),
                HARNESS.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED",
                "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH",
            )

        self.assertEqual(raised.exception.code, "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED")
        self.assertEqual(raised.exception.detail, "RuntimeError")
        self.assertNotIn(secret, raised.exception.detail)

    def test_control_absent_does_not_treat_raw_property_errors_as_absence(self) -> None:
        secret = "UNIQUE-DOCUMENT-CONTENT"
        root = FakeRoot(
            [
                FakeControl(
                    HARNESS.TAB_CLOSE_AUTOMATION_ID,
                    "Edit",
                    property_error=RuntimeError(secret),
                )
            ]
        )
        harness = native_harness(FreshRootFactory([root]))

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.control_absent(
                running_app(),
                HARNESS.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED",
                "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH",
            )

        self.assertEqual(raised.exception.code, "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED")
        self.assertEqual(raised.exception.detail, "RuntimeError")
        self.assertNotIn(secret, raised.exception.detail)

    def test_control_absent_fails_closed_on_post_wrapper_missing_metadata(self) -> None:
        root = FakeRoot(
            [
                FakeControl(
                    HARNESS.TAB_CLOSE_AUTOMATION_ID,
                    "Edit",
                    wrapper_control_type=None,
                )
            ]
        )
        harness = native_harness(FreshRootFactory([root]))

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.control_absent(
                running_app(),
                HARNESS.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED",
                "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH",
            )

        self.assertEqual(raised.exception.code, "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED")
        self.assertEqual(raised.exception.detail, "RuntimeError")

    def test_control_absent_requires_a_successful_zero_result_query(self) -> None:
        root = FakeRoot()
        harness = native_harness(FreshRootFactory([root]))

        self.assertTrue(
            harness.control_absent(
                running_app(),
                HARNESS.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED",
                "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH",
            )
        )

    def test_control_absent_fails_on_a_same_id_wrong_type(self) -> None:
        root = FakeRoot([FakeControl(HARNESS.TAB_CLOSE_AUTOMATION_ID, "Button")])
        harness = native_harness(FreshRootFactory([root]))

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.control_absent(
                running_app(),
                HARNESS.TAB_CLOSE_AUTOMATION_ID,
                "Edit",
                "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED",
                "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH",
            )

        self.assertEqual(raised.exception.code, "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH")



if __name__ == "__main__":
    unittest.main()
