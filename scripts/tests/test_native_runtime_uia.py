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

from scripts.markturbo_tools.native import app as native_app, goal02 as HARNESS, lifecycle as native_lifecycle, selectors, win32 as native_win32
from scripts.markturbo_tools.native import app as native_app, lifecycle as native_lifecycle, runtime, win32 as native_win32

from ._native_support import HASH

SAME_AS_RAW = object()


class FakeControl:
    def __init__(
        self,
        automation_id: str,
        control_type: str,
        *,
        name: str = "",
        class_name: str = "",
        visible: bool = True,
        enabled: bool = True,
        property_error: BaseException | None = None,
        wrapper_automation_id: object = SAME_AS_RAW,
        wrapper_control_type: object = SAME_AS_RAW,
        value: object = "",
        value_results: list[object] | None = None,
        value_pattern_missing: bool = False,
        click_error: BaseException | None = None,
        bounds: tuple[int, int, int, int] = (0, 0, 10, 10),
    ) -> None:
        self.automation_id = automation_id
        self.control_type = control_type
        self.name = name
        self.class_name = class_name
        self.visible = visible
        self.enabled = enabled
        self.property_error = property_error
        self.wrapper_automation_id = wrapper_automation_id
        self.wrapper_control_type = wrapper_control_type
        self.value = value
        self.value_results = value_results
        self.value_pattern_missing = value_pattern_missing
        self.click_error = click_error
        self.bounds = bounds
        self.click_count = 0
        self.invoke_count = 0
        self.focus_count = 0
        self.keyboard_focus = False
        self.value_pattern_count = 0

    def _property(self, value: str) -> str:
        if self.property_error is not None:
            raise self.property_error
        return value

    @property
    def CurrentAutomationId(self) -> str:
        return self._property(self.automation_id)

    @property
    def CurrentControlType(self) -> str:
        return self._property(self.control_type)

    @property
    def CurrentName(self) -> str:
        return self._property(self.name)

    @property
    def CurrentClassName(self) -> str:
        return self._property(self.class_name)


class FakeElementArray:
    def __init__(self, elements: list[FakeControl], get_error: BaseException | None = None) -> None:
        self.elements = elements
        self.get_error = get_error
        self.get_calls: list[int] = []

    @property
    def Length(self) -> int:
        return len(self.elements)

    def GetElement(self, index: int) -> FakeControl:
        self.get_calls.append(index)
        if self.get_error is not None:
            raise self.get_error
        return self.elements[index]


class FakeRoot:
    def __init__(
        self,
        controls: list[FakeControl] | None = None,
        find_error: BaseException | None = None,
        get_error: BaseException | None = None,
    ) -> None:
        self.controls = controls or []
        self.find_error = find_error
        self.get_error = get_error
        self.find_calls: list[tuple[str, tuple[str, str]]] = []
        self.arrays: list[FakeElementArray] = []

    def FindAll(self, scope: str, condition: tuple[str, str]) -> FakeElementArray:
        self.find_calls.append((scope, condition))
        if self.find_error is not None:
            raise self.find_error
        attribute = {"automation-id": "automation_id", "name": "name"}[condition[0]]
        elements = [
            control for control in self.controls if getattr(control, attribute) == condition[1]
        ]
        array = FakeElementArray(elements, self.get_error)
        self.arrays.append(array)
        return array

    def descendants(self, **_query: str) -> list[FakeControl]:
        raise AssertionError("legacy descendants selector must not be used")


class FakeElementInfo:
    def __init__(self, element: FakeControl | FakeRoot) -> None:
        self.element = element
        if isinstance(element, FakeRoot):
            self.automation_id = ""
            self.control_type = "Window"
            return
        automation_id = getattr(element, "wrapper_automation_id", SAME_AS_RAW)
        control_type = getattr(element, "wrapper_control_type", SAME_AS_RAW)
        self.automation_id = (
            element.automation_id if automation_id is SAME_AS_RAW else automation_id
        )
        self.control_type = element.control_type if control_type is SAME_AS_RAW else control_type

    @property
    def name(self) -> str:
        return self.element.CurrentName


class FakeNoPatternError(Exception):
    pass


class FakeValuePattern:
    def __init__(self, control: FakeControl) -> None:
        self.control = control

    @property
    def CurrentValue(self) -> object:
        if self.control.value_results:
            value = self.control.value_results.pop(0)
        else:
            value = self.control.value
        if isinstance(value, BaseException):
            raise value
        return value


class FakeUIAWrapper:
    def __init__(self, element_info: FakeElementInfo) -> None:
        self.element_info = element_info
        self.control = element_info.element

    def is_visible(self) -> bool:
        return self.control.visible

    def is_enabled(self) -> bool:
        return self.control.enabled

    def click_input(self) -> None:
        self.control.click_count += 1
        if self.control.click_error is not None:
            raise self.control.click_error

    def invoke(self) -> None:
        self.control.invoke_count += 1
        if self.control.click_error is not None:
            raise self.control.click_error

    def set_focus(self) -> None:
        self.control.focus_count += 1
        self.control.keyboard_focus = True

    def has_keyboard_focus(self) -> bool:
        return self.control.keyboard_focus

    def rectangle(self) -> object:
        left, top, right, bottom = self.control.bounds
        return type("Rect", (), {"left": left, "top": top, "right": right, "bottom": bottom})()

    @property
    def iface_value(self) -> FakeValuePattern:
        self.control.value_pattern_count += 1
        if self.control.value_pattern_missing:
            raise FakeNoPatternError()
        return FakeValuePattern(self.control)

    @property
    def iface_toggle(self) -> object:
        return self.control.toggle_pattern


class FakeIUIA:
    def __init__(self) -> None:
        self.UIA_dll = type(
            "UIADll",
            (),
            {"UIA_AutomationIdPropertyId": "automation-id", "UIA_NamePropertyId": "name"},
        )()
        self.iuia = self
        self.tree_scope = {"descendants": "descendants"}
        self.known_control_types = {
            name: name for name in ("Button", "Edit", "Group", "TabItem", "Text")
        }
        self.conditions: list[tuple[str, str]] = []

    def CreatePropertyCondition(self, property_id: str, value: str) -> tuple[str, str]:
        condition = (property_id, value)
        self.conditions.append(condition)
        return condition


class FreshRootFactory:
    def __init__(self, roots: list[FakeRoot], roots_by_handle: dict[int, FakeRoot] | None = None) -> None:
        self.roots = roots
        self.roots_by_handle = roots_by_handle or {}
        self.calls = 0
        self.handles: list[int] = []
        self.uia = FakeIUIA()
        self.wrappers: list[FakeUIAWrapper] = []

    def element_info(self, handle_or_element: int | FakeControl) -> FakeElementInfo:
        if not isinstance(handle_or_element, int):
            return FakeElementInfo(handle_or_element)
        self.calls += 1
        self.handles.append(handle_or_element)
        root = self.roots_by_handle.get(handle_or_element)
        if root is None:
            root = self.roots[min(self.calls - 1, len(self.roots) - 1)]
        return FakeElementInfo(root)

    def wrapper(self, element_info: FakeElementInfo) -> FakeUIAWrapper:
        wrapper = FakeUIAWrapper(element_info)
        self.wrappers.append(wrapper)
        return wrapper


def native_harness(factory: FreshRootFactory, timeout: float = 0.1) -> object:
    harness = object.__new__(HARNESS.Goal02Harness)
    harness.uia_element_info_class = factory.element_info
    harness.uia_wrapper_class = factory.wrapper
    harness.iuia_class = lambda: factory.uia
    harness.no_pattern_error_class = FakeNoPatternError
    harness.ui_timeout = timeout
    return harness


def running_app(hwnd: int = 73, exited: bool = False) -> object:
    process = type("Process", (), {"pid": 91, "poll": lambda self: 0 if exited else None})()
    return type("Running", (), {"hwnd": hwnd, "process": process})()


def editor_control() -> FakeControl:
    return FakeControl("", "Edit", name=selectors.EDITOR_NAME)


class FakeEditorWin32:
    """The editor's document behind its own keyboard: Ctrl+A, Ctrl+C, typing."""

    def __init__(self, document: str = "", copies: list[str | None] | None = None) -> None:
        self.document = document
        self.copies = copies
        self.clipboard: str | None = "user clipboard"
        # The clipboard's change count (GetClipboardSequenceNumber).
        self.sequence = 7
        self.shortcuts: list[tuple[int, int]] = []
        self.keys: list[tuple[int, int]] = []
        self.unicode_writes: list[tuple[int, str]] = []
        self.foreground: list[int] = []
        self.frames_waited: list[int] = []
        self.pending_copy = False

    def require_foreground(self, hwnd: int, _timeout: float = 2.0) -> None:
        self.foreground.append(hwnd)

    def wait_frames(self, frames: int = native_win32.FOCUS_SETTLE_FRAMES) -> None:
        self.frames_waited.append(frames)

    def send_shortcut(self, hwnd: int, key: int) -> None:
        self.shortcuts.append((hwnd, key))
        if key == native_win32.VK_C:
            self.pending_copy = True

    def send_shortcuts(self, hwnd: int, keys: tuple[int, ...]) -> None:
        for key in keys:
            self.send_shortcut(hwnd, key)

    def read_clipboard(self, timeout: float | None = None) -> str | None:
        if self.pending_copy:
            self.pending_copy = False
            # nsh-base 0.7.1 copies an empty selection line-wise, so an empty
            # document copies as its one empty line (`editor/commands.rs` `copy`).
            copied = self.copies.pop(0) if self.copies else (self.document or "\n")
            if copied is not None:
                self.clipboard = copied
                self.sequence += 1
        return self.clipboard

    def send_unicode(self, hwnd: int, value: str) -> None:
        self.unicode_writes.append((hwnd, value))
        self.document = value

    def send_key(self, hwnd: int, key: int) -> None:
        self.keys.append((hwnd, key))
        if key == native_win32.VK_BACK:
            self.document = ""


def editor_harness(
    win32: FakeEditorWin32, controls: list[FakeControl] | None = None, timeout: float = 0.1
) -> tuple[object, FakeControl]:
    editor = editor_control()
    harness = native_harness(FreshRootFactory([FakeRoot([editor, *(controls or [])])]), timeout)
    harness.win32 = win32
    harness.read_text_clipboard = win32.read_clipboard
    harness.clipboard_sequence_number = lambda: win32.sequence
    harness.write_text_clipboard = lambda value, deadline=None: setattr(
        win32, "clipboard", value
    )
    return harness, editor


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

        self.assertEqual((fail_code, fail_evidence["status"]), (1, "FAIL"))
        self.assertEqual((block_code, block_evidence["status"]), (2, "BLOCKED"))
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

    def test_editor_text_is_copied_by_select_all_and_read_once_it_lands(self) -> None:
        # An empty document copies line-wise as "\n" (nsh-base 0.7.1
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
                harness.write_text_clipboard = lambda value, deadline=None: writes.append(value)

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
        harness.write_text_clipboard = lambda value, deadline=None: writes.append(value)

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
        harness.write_text_clipboard = lambda value, deadline=None: setattr(
            win32, "clipboard", value
        )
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

        def record(value: str | None, deadline: float | None = None) -> None:
            writes.append(value)
            write_clipboard(value, deadline)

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
        harness.write_text_clipboard = lambda value, deadline=None: writes.append(value)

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

    def test_the_outer_deadline_stops_the_read_before_any_copy(self) -> None:
        fake = FakeClock()
        win32 = FakeEditorWin32("text")
        harness, _editor = editor_harness(win32, timeout=15.0)
        harness.clock, harness.sleep = fake.clock, fake.sleep
        deadlines: list[float | None] = []

        def slow_sentinel(value: str | None, deadline: float | None = None) -> None:
            deadlines.append(deadline)
            fake.now += 0.2
            win32.clipboard = value

        harness.write_text_clipboard = slow_sentinel

        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.wait_editor_fingerprint(running_app(), None, 0.1)

        self.assertEqual(raised.exception.code, "EDITOR_TEXT_TIMEOUT")
        self.assertEqual(deadlines, [100.1])
        self.assertEqual(win32.shortcuts, [])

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
    """A relay round trip around a sentinel write is retried, never read as the
    editor's text."""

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

    def test_a_relayed_previous_text_never_passes_a_copy_that_did_not_land(self) -> None:
        class LateRelay(RelayingClipboardWin32):
            def send_shortcuts(self, hwnd: int, keys: tuple[int, ...]) -> None:
                super().send_shortcuts(hwnd, keys)
                self.clipboard = "previous expected document"
                self.sequence += 1

        win32 = LateRelay("wrong current document", replacements=0)
        win32.copies = [None, None]
        harness = self.relay_harness(win32)

        with mock.patch.object(native_app, "write_clipboard_text", win32.raw_write):
            with self.assertRaises(runtime.HarnessFailure) as raised:
                harness.wait_editor_fingerprint(
                    running_app(), runtime.fingerprint_text("previous expected document"), 1.0
                )

        self.assertEqual(raised.exception.code, "EDITOR_TEXT_TIMEOUT")
        self.assertEqual(win32.shortcuts.count((73, native_win32.VK_C)), 2)

    def test_a_replayed_harness_sentinel_resends_once_then_blocks(self) -> None:
        class ReplayEarlierSentinel(RelayingClipboardWin32):
            def __init__(self, document: str) -> None:
                super().__init__(document, replacements=0)
                self.dispatches = 0

            def send_shortcuts(self, hwnd: int, keys: tuple[int, ...]) -> None:
                super().send_shortcuts(hwnd, keys)
                self.dispatches += 1

            def relay_read(self, timeout: float | None = None) -> str | None:
                value = super().relay_read(timeout)
                if self.dispatches >= 2 and self.raw_writes:
                    self.clipboard = self.raw_writes[0]
                    self.sequence += 1
                return self.clipboard

        win32 = ReplayEarlierSentinel("text")
        harness = self.relay_harness(win32)

        with mock.patch.object(native_app, "write_clipboard_text", win32.raw_write):
            self.assertEqual(
                harness.read_editor_fingerprint(running_app()),
                runtime.fingerprint_text("text"),
            )
            win32.copies = [None] * 10
            with self.assertRaises(runtime.HarnessBlocked) as raised:
                harness.read_editor_fingerprint(running_app())

        self.assertEqual(raised.exception.code, "EDITOR_COPY_REPLAY")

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
