"""The app page object: one UIA-driven view of the running MarkTurbo window.

`NativeHarness` owns the UI Automation steps and `RunningApp` one launched
process; the raw Windows surface lives in `win32`, and one run's lifecycle in
`lifecycle`.
"""

from __future__ import annotations

import contextlib
import subprocess
import time
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .runtime import (
    Fingerprint,
    HarnessBlocked,
    HarnessFailure,
    SecurityContext,
    count,
    fingerprint_text,
    safe_exception_name,
    security_context_failure,
    sha256_file,
    wait_until,
)
from .selectors import (
    EDITOR_NAME,
    GUARD_BUTTON_AUTOMATION_IDS,
    MENU_BUTTON_AUTOMATION_ID,
    MENU_QUIT_AUTOMATION_ID,
    MENU_SAVE_AUTOMATION_ID,
    MENU_WEB_AUTOMATION_ID,
    QUIT_GUARD_BUTTON_AUTOMATION_IDS,
    SIDEBAR_PANEL_AUTOMATION_ID,
    VIEW_BUTTON_AUTOMATION_ID,
)
from .win32 import (
    FOREGROUND_TIMEOUT_SECONDS,
    LaunchSpec,
    MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP,
    OwnedProcess,
    VK_A,
    VK_B,
    VK_BACK,
    VK_C,
    VK_ESCAPE,
    Win32,
    build_launch_spec,
    clipboard_sequence_number,
    clipboard_sentinel,
    launch_failure_code,
    mouse_input,
    read_clipboard_text,
    write_clipboard_text,
    write_clipboard_text_verified,
)


# How the nsh 0.7.1 UI appears in Windows UI Automation. Verified against the
# nsh-platform-windows 0.7.1 crate source:
#
# * AutomationId is the view's `.test_id(..)` (access/uia.rs), but only on a
#   view that is itself a UIA element. Plain wrappers are looked through
#   (access.rs `control_for` and `children`). `prims::quiet_action`/
#   `primary_action` and the guard card's
#   actions are the pressable Button view itself, so each carries its own
#   AutomationId (for example `guard-save`, `welcome-new-file`) and is found by
#   it; anonymous name lookups do not see them.
# * Name is the accessibility label, else a text view's visible text, else the
#   folded content of a grouping control such as a Button (access.rs `name_of`).
# * ControlType follows the role, else Text for text views, Edit for inputs,
#   Image for labelled images, Button for pressable views, Group for labelled
#   or explicitly accessible views, and Pane for scrolls (access.rs).
# * Invoke is offered by views with a Press handler or an `activate` action,
#   never by toggles (access/uia.rs); it delivers one whole press, so it cannot
#   charge the consent card's hold (`ui/consent.rs` `send_button`). Value is
#   offered by inputs only; the source editor's input is its IME sink, not
#   the document (nsh-base's editor view and controller), so it is read through the
#   editor's own Select All + Copy, which writes the exact text
#   (system.rs `set_clipboard_text`). SetFocus supports inputs and focusable
#   views (access/uia.rs and access.rs).
# The visual matrix drives both interface languages. Keep callers' view names
# independent of the window's locale, but require the full accessible label.
_VIEW_BUTTON_NAMES = {
    "View: Edit — switch to Split": "Edit",
    "View: Split — switch to Preview": "Split",
    "View: Preview — switch to Edit": "Preview",
    "视图：编辑 — 切换到分栏": "Edit",
    "视图：分栏 — 切换到预览": "Split",
    "视图：预览 — 切换到编辑": "Preview",
}
GUARD_HEADING = "Close without saving?"
GUARD_BUTTON_NAMES = {"Save": "Save", "Discard": "Don't save", "Cancel": "Cancel"}
# The window-close and quit guard (`GuardKind::QuitApp`): the tab's card with
# the quit heading and Save label; the buttons keep their automation ids.
QUIT_GUARD_HEADING = "Quit without saving?"
QUIT_GUARD_BUTTON_NAMES = {"Save": "Save all", "Discard": "Don't save", "Cancel": "Cancel"}
CONFLICT_HEADING = "Changed on disk"
LIFECYCLE_CLICK_FAILURE_CODES = {
    "Save": "LIFECYCLE_SAVE_CLICK_FAILED",
    "Discard": "LIFECYCLE_DISCARD_CLICK_FAILED",
    "Cancel": "LIFECYCLE_CANCEL_CLICK_FAILED",
}

# Where a launch clicks when Windows refuses it the foreground: in the title
# row's left padding (`ui/titlebar.rs`, `RAIL_W + COLUMN_GAP` = 84 px wide,
# `TITLE_ROW_H` = 32 px high), a drag region at any scale of at least 100 %,
# which holds no control. Physical pixels from the window's top-left corner.
TITLE_ROW_CLICK_POINT = (24, 16)
# The longest a step nested inside an outer wait (one editor copy inside an
# exact-bytes wait) may take, and never past the outer wait's deadline.
INNER_WAIT_SECONDS = 2.0
# How long a request may take to reach a loopback after its consent hold
# returns; a hold that sent nothing fails here, not at the answer's wait.
REQUEST_SENT_TIMEOUT_SECONDS = 5.0
# How often a wait for a file's exact bytes hashes it.
FILE_POLL_SECONDS = 0.1


@dataclass
class RunningApp:
    process: OwnedProcess
    window: Any
    hwnd: int
    spec: LaunchSpec
    security_context: SecurityContext
    app_log_path: Path


# An editor read resends Ctrl+C once when the copy has not landed this long
# after the first, and polls the clipboard text this often.
COPY_RESEND_SECONDS = 0.3
CLIPBOARD_POLL_SECONDS = 0.01


class NativeHarness:
    # The harness's own waits read these; tests replace them on an instance
    # with a fake clock. They resolve `time.*` per call, so patching the
    # module's `time` also reaches them.
    def clock(self) -> float:
        return time.perf_counter()

    def sleep(self, seconds: float) -> None:
        time.sleep(seconds)

    # The deadline of the outermost wait in progress (`bounded_by`).
    _deadline: float | None = None
    # `clock()` when the last editor read asked the app to copy: the instant
    # the read's text was sampled, before any clipboard wait.
    last_editor_sample_at: float | None = None

    def __init__(
        self,
        copied_exe: Path,
        root: Path,
        ui_timeout: float,
        win32: Win32,
        application_class: Any,
        uia_element_info_class: Any,
        uia_wrapper_class: Any,
        iuia_class: Any,
        no_pattern_error_class: Any,
        parent_context: SecurityContext,
    ) -> None:
        self.copied_exe = copied_exe
        self.root = root
        self.ui_timeout = ui_timeout
        self.win32 = win32
        self.application_class = application_class
        self.uia_element_info_class = uia_element_info_class
        self.uia_wrapper_class = uia_wrapper_class
        self.iuia_class = iuia_class
        self.no_pattern_error_class = no_pattern_error_class
        self.parent_context = parent_context
        self.processes: list[OwnedProcess] = []

    _clipboard_sentinels: frozenset[str] = frozenset()

    @contextlib.contextmanager
    def bounded_by(self, timeout: float) -> Iterator[None]:
        """Run waits nested inside an outer wait that must end within `timeout`."""
        previous = self._deadline
        deadline = self.clock() + timeout
        self._deadline = deadline if previous is None else min(previous, deadline)
        try:
            yield
        finally:
            self._deadline = previous

    def inner_timeout(self) -> float | None:
        """A nested step's wait: at most `INNER_WAIT_SECONDS` and never past the
        outer deadline; None (the step's own default) outside any outer wait."""
        if self._deadline is None:
            return None
        return max(0.0, min(INNER_WAIT_SECONDS, self._deadline - self.clock()))

    def case_roots(self, case_id: str) -> tuple[Path, Path, Path, Path]:
        case_root = (self.root / "cases" / case_id).resolve()
        data_root = (case_root / "data").resolve()
        config_root = (case_root / "config").resolve()
        workspace_root = (case_root / "workspace").resolve()
        stderr_path = (case_root / "stderr.log").resolve()
        for directory in (data_root, config_root, workspace_root):
            directory.mkdir(parents=True, exist_ok=True)
        return data_root, config_root, workspace_root, stderr_path

    def launch_app(
        self,
        target: Path | None,
        data_root: Path,
        config_root: Path,
        workspace_root: Path,
        stderr_path: Path,
    ) -> RunningApp:
        spec = build_launch_spec(
            self.copied_exe,
            target,
            data_root,
            config_root,
            workspace_root,
            stderr_path,
            ephemeral_openai_api_key=self.openai_api_key_for_child(),
        )
        process = OwnedProcess(self.win32, spec)
        self.processes.append(process)
        try:
            process.start()
        except OSError as error:
            raise HarnessFailure(launch_failure_code(error), safe_exception_name(error)) from None
        if process.poll() is not None:
            raise HarnessFailure("PROCESS_EXITED_BEFORE_UI")
        child_context = self.win32.security_context(process.pid)
        if failure := security_context_failure(self.parent_context, child_context):
            raise HarnessBlocked(failure)
        try:
            app = self.application_class(backend="uia").connect(
                process=process.pid, timeout=self.ui_timeout
            )
            window = app.top_window()
            window.wait("exists visible enabled ready", timeout=self.ui_timeout)
            hwnd = int(window.handle)
        except Exception as error:
            if process.poll() is not None:
                raise HarnessFailure("PROCESS_EXITED_BEFORE_UI") from None
            raise HarnessFailure("MAIN_WINDOW_UIA_TIMEOUT", safe_exception_name(error)) from None
        if not hwnd:
            raise HarnessBlocked("UIA_MAIN_WINDOW_HANDLE_MISSING")
        try:
            self.win32.require_foreground(hwnd, FOREGROUND_TIMEOUT_SECONDS)
        except HarnessBlocked as error:
            if error.code != "FOREGROUND_PERMISSION_DENIED":
                raise
            try:
                window.click_input(coords=TITLE_ROW_CLICK_POINT)
            except Exception:
                raise error from None
            self.win32.require_foreground(hwnd, FOREGROUND_TIMEOUT_SECONDS)
        return RunningApp(
            process,
            window,
            hwnd,
            spec,
            child_context,
            data_root / "logs" / f"markturbo-{process.pid}.log",
        )

    def openai_api_key_for_child(self) -> str | None:
        """Return the one process-only credential a native harness may restore."""
        return None
    def launch(
        self,
        target: Path,
        data_root: Path,
        config_root: Path,
        workspace_root: Path,
        stderr_path: Path,
    ) -> RunningApp:
        running = self.launch_app(
            target, data_root, config_root, workspace_root, stderr_path
        )
        self.activate_source_layout(running)
        return running

    def fresh_uia_root(self, hwnd: int) -> Any:
        return self.uia_element_info_class(hwnd)

    def control_by_id(
        self,
        hwnd: int,
        automation_id: str,
        control_type: str,
        mismatch_code: str,
        expected_name: str | None = None,
        expected_class_name: str | None = None,
    ) -> Any | None:
        count("uia_queries")
        uia = self.iuia_class()
        condition = uia.iuia.CreatePropertyCondition(
            uia.UIA_dll.UIA_AutomationIdPropertyId, automation_id
        )
        elements = self.fresh_uia_root(hwnd).element.FindAll(
            uia.tree_scope["descendants"], condition
        )
        if elements.Length == 0:
            return None
        if elements.Length != 1:
            raise HarnessFailure(mismatch_code)
        element = elements.GetElement(0)
        expected_control_type = uia.known_control_types[control_type]
        if (
            element.CurrentAutomationId != automation_id
            or element.CurrentControlType != expected_control_type
            or (expected_name is not None and element.CurrentName != expected_name)
            or (
                expected_class_name is not None
                and element.CurrentClassName != expected_class_name
            )
        ):
            raise HarnessFailure(mismatch_code)
        control = self.uia_wrapper_class(self.uia_element_info_class(element))
        info = control.element_info
        if info.automation_id is None or info.control_type is None:
            raise RuntimeError("UIA_CONTROL_PROPERTIES_UNAVAILABLE")
        if info.automation_id != automation_id or info.control_type != control_type:
            raise HarnessFailure(mismatch_code)
        return control

    def control_by_name(
        self,
        hwnd: int,
        name: str,
        control_type: str,
        mismatch_code: str,
        *,
        anonymous: bool = True,
    ) -> Any | None:
        """The one control of `control_type` named `name`.

        `anonymous` keeps only elements without an AutomationId, such as the
        source editor and card headings, so a control with its own id that
        happens to share the label never matches.
        """
        matches = self.controls_by_name(hwnd, name, control_type, anonymous=anonymous)
        if not matches:
            return None
        if len(matches) != 1:
            raise HarnessFailure(mismatch_code)
        return matches[0]

    def controls_by_name(
        self, hwnd: int, name: str, control_type: str, *, anonymous: bool = True
    ) -> list[Any]:
        count("uia_queries")
        uia = self.iuia_class()
        condition = uia.iuia.CreatePropertyCondition(uia.UIA_dll.UIA_NamePropertyId, name)
        elements = self.fresh_uia_root(hwnd).element.FindAll(
            uia.tree_scope["descendants"], condition
        )
        expected_control_type = uia.known_control_types[control_type]
        controls = []
        for index in range(elements.Length):
            element = elements.GetElement(index)
            if element.CurrentName != name or element.CurrentControlType != expected_control_type:
                continue
            if anonymous and element.CurrentAutomationId:
                continue
            control = self.uia_wrapper_class(self.uia_element_info_class(element))
            if control.element_info.control_type is None:
                raise RuntimeError("UIA_CONTROL_PROPERTIES_UNAVAILABLE")
            controls.append(control)
        return controls

    def _wait_ready(
        self,
        lookup: Callable[[], Any | None],
        timeout_code: str,
        timeout: float | None,
    ) -> Any:
        last_failure_type: str | None = None

        def locate() -> Any | None:
            nonlocal last_failure_type
            try:
                control = lookup()
                if control is None:
                    return None
                if not control.is_visible() or not control.is_enabled():
                    return None
            except HarnessFailure:
                raise
            except Exception as error:
                last_failure_type = safe_exception_name(error)
                return None
            return control

        try:
            return wait_until(
                locate,
                self.ui_timeout if timeout is None else timeout,
                timeout_code,
                interval=0.025,
                clock=self.clock,
                sleep=self.sleep,
            )
        except HarnessFailure as error:
            if error.code == timeout_code and last_failure_type is not None:
                raise HarnessFailure(timeout_code, last_failure_type) from None
            raise

    def find_control(
        self,
        app: RunningApp,
        automation_id: str,
        control_type: str,
        timeout_code: str,
        mismatch_code: str,
        timeout: float | None = None,
    ) -> Any:
        return self._wait_ready(
            lambda: self.control_by_id(app.hwnd, automation_id, control_type, mismatch_code),
            timeout_code,
            timeout,
        )

    def find_named(
        self,
        app: RunningApp,
        name: str,
        control_type: str,
        timeout_code: str,
        mismatch_code: str,
        timeout: float | None = None,
        *,
        anonymous: bool = True,
    ) -> Any:
        return self._wait_ready(
            lambda: self.control_by_name(
                app.hwnd, name, control_type, mismatch_code, anonymous=anonymous
            ),
            timeout_code,
            timeout,
        )

    def name_present(self, app: RunningApp, name: str, control_type: str) -> bool:
        """Whether any control of `control_type` carries `name` (ids allowed)."""
        try:
            return bool(self.controls_by_name(app.hwnd, name, control_type, anonymous=False))
        except HarnessFailure:
            raise
        except Exception as error:
            raise HarnessFailure("UIA_NAME_QUERY_FAILED", safe_exception_name(error)) from None

    def wait_name(
        self, app: RunningApp, name: str, control_type: str, timeout_code: str,
        timeout: float | None = None,
    ) -> None:
        """Wait for a control named `name`. A query that fails while the UI
        rebuilds (an element gone mid-read) is a poll that saw nothing yet,
        as in `_wait_ready`; the timeout keeps the last failure's type."""
        last_failure_type: str | None = None

        def present() -> bool:
            nonlocal last_failure_type
            try:
                return self.name_present(app, name, control_type)
            except HarnessFailure as error:
                if error.code != "UIA_NAME_QUERY_FAILED":
                    raise
                last_failure_type = error.detail or None
                return False

        try:
            wait_until(
                present,
                self.ui_timeout if timeout is None else timeout,
                timeout_code,
                interval=0.05,
            )
        except HarnessFailure as error:
            if error.code == timeout_code and last_failure_type is not None:
                raise HarnessFailure(timeout_code, last_failure_type) from None
            raise

    def click_control(self, control: Any, failure_code: str) -> None:
        try:
            control.click_input()
        except Exception as error:
            raise HarnessFailure(failure_code, safe_exception_name(error)) from None

    def invoke_control(self, control: Any, failure_code: str) -> None:
        """One whole press through the UIA Invoke pattern (no pointer)."""
        try:
            control.invoke()
        except Exception as error:
            raise HarnessFailure(failure_code, safe_exception_name(error)) from None

    def settled_control_centre(self, control: Any, failure_code: str) -> tuple[int, int]:
        """The control's centre, taken once two reads 50 ms apart agree.

        A card glides in, so a centre taken mid-glide can leave a pointer
        press beside the control.
        """

        def centre() -> tuple[int, int]:
            try:
                rectangle = control.rectangle()
            except Exception as error:
                raise HarnessFailure(failure_code, safe_exception_name(error)) from None
            return (
                (rectangle.left + rectangle.right) // 2,
                (rectangle.top + rectangle.bottom) // 2,
            )

        previous = centre()
        self.sleep(0.05)

        def settled() -> tuple[int, int] | None:
            nonlocal previous
            current = centre()
            if current == previous:
                return current
            previous = current
            return None

        return wait_until(
            settled,
            self.ui_timeout,
            f"{failure_code}_TARGET_UNSETTLED",
            interval=0.05,
            clock=self.clock,
            sleep=self.sleep,
        )

    def hold_control(
        self, app: RunningApp, control: Any, seconds: float, failure_code: str
    ) -> None:
        """Press and hold the pointer at the control's centre, then release."""
        x, y = self.settled_control_centre(control, failure_code)
        self.win32.press_and_hold(app.hwnd, x, y, seconds)

    def hold_consent_until_sent(
        self,
        app: RunningApp,
        control: Any,
        seconds: float,
        failure_code: str,
        *,
        await_sent: Callable[[], None],
        card_open: Callable[[], bool],
        not_sent_code: str,
        on_attempt: Callable[[int], None] | None = None,
    ) -> int:
        """Hold the consent control until its authorization lands.

        A hold that lands as the card settles can go unseen, so while the
        card is still open and nothing was sent, hold once more. `await_sent`
        raises `not_sent_code` when the authorization did not arrive; any
        other failure propagates at once.
        """
        for attempt in (1, 2):
            if on_attempt is not None:
                on_attempt(attempt)
            self.hold_control(app, control, seconds, failure_code)
            try:
                await_sent()
                return attempt
            except HarnessFailure as error:
                if attempt == 2 or error.code != not_sent_code or not card_open():
                    raise
        raise HarnessFailure(not_sent_code)

    def aim_control(self, app: RunningApp, control: Any, failure_code: str) -> None:
        """Move the pointer to the control's centre without pressing.

        The move is separate from the press so the caller can sample state
        after the move instead of during it.
        """
        x, y = self.settled_control_centre(control, failure_code)
        self.win32.require_foreground(app.hwnd, FOREGROUND_TIMEOUT_SECONDS)
        self.win32.move_cursor(x, y)

    def click_aimed_control(
        self,
        app: RunningApp,
        failure_code: str,
        last_sample: Callable[[], None] | None = None,
    ) -> None:
        """Restore the foreground, run `last_sample`, then press the aimed point.

        `last_sample` runs after the foreground is verified and with no wait
        before the press: a write landing while the foreground is recovered
        is seen by the sample, never hidden under the press that confirms
        it. The press itself does not move the pointer.
        """
        self.win32.require_foreground(app.hwnd, FOREGROUND_TIMEOUT_SECONDS)
        if last_sample is not None:
            last_sample()
        try:
            self.win32.send_inputs(
                [mouse_input(MOUSEEVENTF_LEFTDOWN), mouse_input(MOUSEEVENTF_LEFTUP)]
            )
        except Exception as error:
            raise HarnessFailure(failure_code, safe_exception_name(error)) from None

    def _press_menu_anchor(self, app: RunningApp) -> None:
        anchor = self.find_control(
            app,
            MENU_BUTTON_AUTOMATION_ID,
            "Button",
            "MENU_BUTTON_UIA_TIMEOUT",
            "MENU_BUTTON_UIA_CONTRACT_MISMATCH",
        )
        self.invoke_control(anchor, "MENU_BUTTON_INVOKE_FAILED")

    def menu_command(self, app: RunningApp, automation_id: str) -> None:
        """Run one title-menu command: open Settings and invoke the row."""
        code = automation_id.upper().replace("-", "_")
        if self.control_by_id(
            app.hwnd, automation_id, "Button", f"{code}_UIA_CONTRACT_MISMATCH"
        ) is None:
            self._press_menu_anchor(app)
        item = self.find_control(
            app, automation_id, "Button", f"{code}_UIA_TIMEOUT", f"{code}_UIA_CONTRACT_MISMATCH"
        )
        self.invoke_control(item, f"{code}_INVOKE_FAILED")

    def _view_button(self, app: RunningApp, previous: str | None = None) -> tuple[Any, str]:
        name = ""

        def locate() -> Any | None:
            nonlocal name
            button = self.control_by_id(
                app.hwnd, VIEW_BUTTON_AUTOMATION_ID, "Button", "TITLE_VIEW_UIA_CONTRACT_MISMATCH"
            )
            if button is None:
                return None
            name = button.element_info.name or ""
            return button if name != previous else None

        button = self._wait_ready(locate, "TITLE_VIEW_UIA_TIMEOUT", None)
        return button, name

    def view_button_name(self, app: RunningApp) -> str:
        return self._view_button(app)[1]

    def view_command(self, app: RunningApp, view: str) -> None:
        """Reach the requested view in at most one full cycle of title-view."""
        button, name = self._view_button(app)
        for presses in range(4):
            current = _VIEW_BUTTON_NAMES.get(name)
            if current == view:
                return
            if current is None or presses == 3:
                raise HarnessFailure("TITLE_VIEW_UIA_CONTRACT_MISMATCH")
            self.invoke_control(button, "TITLE_VIEW_INVOKE_FAILED")
            button, name = self._view_button(app, previous=name)

    def _compatibility_button(self, app: RunningApp) -> Any | None:
        return self.control_by_id(
            app.hwnd, MENU_WEB_AUTOMATION_ID, "Button", "TITLE_MENU_WEB_UIA_CONTRACT_MISMATCH"
        )

    def _open_compatibility_switch(self, app: RunningApp) -> tuple[Any, bool]:
        button = self._compatibility_button(app)
        # A closing menu keeps its old, disabled rows until the fade ends.
        if button is None or not button.is_enabled():
            self._press_menu_anchor(app)
        button = self._wait_ready(
            lambda: self._compatibility_button(app), "TITLE_MENU_WEB_UIA_TIMEOUT", None
        )
        # nsh maps Switch to a UIA Button with Toggle, not Invoke. Its On/Off
        # text is folded into the control rather than exposed on its own.
        try:
            toggle = button.iface_toggle
            checked = toggle.CurrentToggleState
        except self.no_pattern_error_class:
            raise HarnessFailure("TITLE_MENU_WEB_UIA_CONTRACT_MISMATCH") from None
        except Exception as error:
            raise HarnessFailure("TITLE_MENU_WEB_UIA_QUERY_FAILED", safe_exception_name(error)) from None
        if checked not in (0, 1):
            raise HarnessFailure("TITLE_MENU_WEB_UIA_CONTRACT_MISMATCH")
        return toggle, checked == 1

    def compatibility_state(self, app: RunningApp) -> bool:
        """Read the Web renderer's checked state and dismiss its menu."""
        _toggle, checked = self._open_compatibility_switch(app)
        self.win32.send_key(app.hwnd, VK_ESCAPE)
        return checked

    def set_compatibility(self, app: RunningApp, on: bool) -> None:
        toggle, checked = self._open_compatibility_switch(app)
        if checked == on:
            self.win32.send_key(app.hwnd, VK_ESCAPE)
            return
        try:
            toggle.Toggle()
        except Exception as error:
            raise HarnessFailure("TITLE_MENU_WEB_INVOKE_FAILED", safe_exception_name(error)) from None

        def closed() -> bool:
            button = self._compatibility_button(app)
            return button is None or not button.is_enabled()

        wait_until(
            closed, self.ui_timeout, "TITLE_MENU_WEB_CLOSE_UIA_TIMEOUT",
            interval=0.025, clock=self.clock, sleep=self.sleep,
        )

    def sidebar_collapsed(self, app: RunningApp) -> bool:
        """Whether the expanded sidebar panel is absent from UIA."""
        return self.control_absent(
            app, SIDEBAR_PANEL_AUTOMATION_ID, "Group",
            "SIDEBAR_PANEL_UIA_QUERY_FAILED", "SIDEBAR_PANEL_UIA_CONTRACT_MISMATCH",
        )

    def ensure_sidebar_open(self, app: RunningApp) -> None:
        if not self.sidebar_collapsed(app):
            return
        self.win32.send_shortcuts(app.hwnd, (VK_B,))
        self.find_control(
            app, SIDEBAR_PANEL_AUTOMATION_ID, "Group",
            "SIDEBAR_PANEL_UIA_TIMEOUT", "SIDEBAR_PANEL_UIA_CONTRACT_MISMATCH",
        )

    def save_via_menu(self, app: RunningApp) -> None:
        self.menu_command(app, MENU_SAVE_AUTOMATION_ID)

    def quit_via_menu(self, app: RunningApp) -> None:
        self.menu_command(app, MENU_QUIT_AUTOMATION_ID)

    def editor_control(self, app: RunningApp, timeout: float | None = None) -> Any:
        return self.find_named(
            app,
            EDITOR_NAME,
            "Edit",
            "SOURCE_EDITOR_UIA_TIMEOUT",
            "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH",
            timeout,
        )

    def activate_source_layout(self, app: RunningApp) -> None:
        """Return to Edit and wait until the source editor is ready."""
        self.view_command(app, "Edit")
        self.editor_control(app)

    def control_absent(
        self,
        app: RunningApp,
        automation_id: str,
        control_type: str,
        query_failure_code: str,
        mismatch_code: str,
    ) -> bool:
        try:
            control = self.control_by_id(
                app.hwnd, automation_id, control_type, mismatch_code
            )
            return control is None
        except Exception as error:
            if isinstance(error, HarnessFailure):
                raise
            raise HarnessFailure(query_failure_code, safe_exception_name(error)) from None

    def editor_absent_while_running(self, app: RunningApp) -> bool:
        if app.process.poll() is not None:
            raise HarnessFailure("PROCESS_EXITED_DURING_TAB_CLOSE")
        try:
            return self.control_by_name(
                app.hwnd,
                EDITOR_NAME,
                "Edit",
                "DISCARD_EDITOR_ABSENCE_UIA_CONTRACT_MISMATCH",
            ) is None
        except HarnessFailure:
            raise
        except Exception as error:
            raise HarnessFailure(
                "DISCARD_EDITOR_ABSENCE_UIA_QUERY_FAILED", safe_exception_name(error)
            ) from None

    def focus_editor(self, app: RunningApp, timeout: float | None = None) -> None:
        self._focus_editor_control(app, self.editor_control(app, timeout))

    def _focus_editor_control(self, app: RunningApp, editor: Any) -> None:
        """Give `editor` the keyboard: UIA SetFocus only when it lacks the
        focus, then the window the foreground."""
        try:
            focused = bool(editor.has_keyboard_focus())
        except Exception:
            focused = False
        if not focused:
            try:
                editor.set_focus()
            except Exception as error:
                raise HarnessFailure("EDITOR_FOCUS_FAILED", safe_exception_name(error)) from None
        self.win32.require_foreground(app.hwnd, FOREGROUND_TIMEOUT_SECONDS)
        if not focused:
            # The editor binds its own keys (Ctrl+Enter: a new line) as it
            # takes the focus, and the app binds its Ctrl+Enter again after
            # it; both reach the window's keymap with a later frame. A user
            # never presses a key within those frames, so neither does this.
            self.win32.wait_frames()

    def read_text_clipboard(self, timeout: float | None = None) -> str | None:
        return read_clipboard_text(timeout)

    def clipboard_sequence_number(self) -> int:
        return clipboard_sequence_number()

    def _clipboard_copied_text(
        self,
        sentinel: str,
        sequence_before: int,
        timeout: float,
        *,
        resend_allowed: bool,
    ) -> str | None:
        """The copied text once a read is trustworthy, else None within `timeout`.

        A value counts only once the change count has moved past
        `sequence_before` (taken as the copy was dispatched): the Remote
        Desktop clipboard relay can move the count and replay text after the
        sentinel was verified, but not past a snapshot taken as the copy went
        out. A sentinel an earlier read wrote is never document text, so it is
        a replay even with such a move; after the one resend it makes the
        clipboard untrustworthy.
        """
        deadline = self.clock() + timeout
        while True:
            value = self.read_text_clipboard()
            if value is not None and value != sentinel:
                if value in self._clipboard_sentinels:
                    if not resend_allowed:
                        raise HarnessBlocked("EDITOR_COPY_REPLAY")
                elif self.clipboard_sequence_number() != sequence_before:
                    return value
            if self.clock() >= deadline:
                return None
            self.sleep(CLIPBOARD_POLL_SECONDS)

    def write_text_clipboard(self, value: str | None, deadline: float | None = None) -> None:
        """Put `value` on the clipboard only once it reads back.

        The Remote Desktop clipboard relay can replace the write before it
        reaches the clipboard, so every write is verified and rewritten; the
        retries a relay costs are counted as `clipboard_retries`. `deadline`
        bounds the write by an editor read's outer wait.
        """
        write_clipboard_text_verified(
            value,
            write_clipboard_text,
            self.read_text_clipboard,
            self.clipboard_sequence_number,
            clock=self.clock,
            sleep=self.sleep,
            deadline=deadline,
        )

    def forget_clipboard_text(self, expected: Fingerprint) -> None:
        """Empties the clipboard when it already holds `expected`.

        A dropped copy must not read back the awaited text an earlier read
        left on the clipboard; emptied, it has nothing to pass on. Any
        other text is left alone: its own comparison fails and retries.
        """
        current = self.read_text_clipboard()
        if current is not None and fingerprint_text(current) == expected:
            self.write_text_clipboard(None)

    def wait_clipboard_text(self, timeout_code: str, reject: str | None = None) -> str:
        """The clipboard's text once something (even an empty text) arrives.

        A `reject` value (an editor read's sentinel) never counts: while the
        clipboard still holds it, the copy it preceded has not landed.
        Inside an outer wait (`bounded_by`) this is a nested step and waits at
        most `inner_timeout()`; on its own it waits `ui_timeout`.
        """

        def copied() -> tuple[str] | None:
            value = self.read_text_clipboard()
            if value is None or value == reject:
                return None
            return (value,)

        timeout = self.inner_timeout()
        (value,) = wait_until(
            copied,
            self.ui_timeout if timeout is None else timeout,
            timeout_code,
            interval=0.025,
            clock=self.clock,
            sleep=self.sleep,
        )
        return value

    def read_editor_text(self, app: RunningApp, editor: Any | None = None) -> str:
        """The editor's exact document through its own Select All + Copy.

        A unique sentinel replaces the clipboard before every copy, and the
        read accepts only text that is not the sentinel nor any earlier
        read's sentinel, and only after the change count moved past the
        snapshot taken as the copy was dispatched: a dropped copy leaves a
        value the read rejects whatever the Remote Desktop clipboard relay
        replays or moves. A copy still not on the clipboard after
        `COPY_RESEND_SECONDS` is asked for once more (`copy_resends`), and a
        replayed sentinel after that blocks as `EDITOR_COPY_REPLAY`. The
        session saved the user's clipboard once and restores it when the run
        ends. Nothing read here is written to evidence except its fingerprint.
        `editor` is the editor control a caller already found; without one it
        is looked up here.
        """
        count("editor_reads")
        if editor is None:
            editor = self.editor_control(app, self.inner_timeout())
        self._focus_editor_control(app, editor)
        timeout = self.inner_timeout()
        timeout = self.ui_timeout if timeout is None else timeout
        deadline = self.clock() + timeout
        sentinel = clipboard_sentinel()
        try:
            self.write_text_clipboard(sentinel, deadline)
        except HarnessBlocked as error:
            if error.code != "CLIPBOARD_TEXT_READ_FAILED" or self.clock() < deadline:
                raise
            raise HarnessFailure("EDITOR_COPY_TIMEOUT") from None
        self._clipboard_sentinels = self._clipboard_sentinels | {sentinel}
        if self.clock() >= deadline:
            raise HarnessFailure("EDITOR_COPY_TIMEOUT")
        self.win32.send_shortcuts(app.hwnd, (VK_A, VK_C))
        self.last_editor_sample_at = self.clock()
        sequence_before = self.clipboard_sequence_number()
        value = self._clipboard_copied_text(
            sentinel,
            sequence_before,
            min(COPY_RESEND_SECONDS, max(0.0, deadline - self.clock())),
            resend_allowed=True,
        )
        if value is None:
            count("copy_resends")
            if self.clock() >= deadline:
                raise HarnessFailure("EDITOR_COPY_TIMEOUT")
            self.win32.send_shortcut(app.hwnd, VK_C)
            self.last_editor_sample_at = self.clock()
            sequence_before = self.clipboard_sequence_number()
            value = self._clipboard_copied_text(
                sentinel,
                sequence_before,
                max(0.0, deadline - self.clock()),
                resend_allowed=False,
            )
            if value is None:
                raise HarnessFailure("EDITOR_COPY_TIMEOUT")
        return value

    def read_editor_fingerprint(self, app: RunningApp) -> Fingerprint | None:
        """One editor read on one UIA query: the editor found here is the one
        focused and copied; None while there is no ready editor."""
        editor = self.control_by_name(
            app.hwnd, EDITOR_NAME, "Edit", "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH"
        )
        if editor is None or not editor.is_visible() or not editor.is_enabled():
            return None
        return fingerprint_text(self.read_editor_text(app, editor))

    def editor_fingerprint(self, app: RunningApp) -> Fingerprint:
        fingerprint, _ = self.wait_editor_fingerprint(app, None, self.ui_timeout)
        return fingerprint

    def replace_editor(self, app: RunningApp, value: str) -> Fingerprint:
        self.focus_editor(app)
        self.win32.send_shortcut(app.hwnd, VK_A)
        if value:
            self.win32.send_unicode(app.hwnd, value)
            actual, _ = self.wait_editor_fingerprint(
                app, fingerprint_text(value), self.ui_timeout
            )
            return actual
        self.win32.send_key(app.hwnd, VK_BACK)
        # An empty document copies line-wise as its one empty line, "\n"
        # (nsh-base 0.7.1 `editor/commands.rs` `copy`). Backspace over Select
        # All leaves no line break behind, so here "\n" can only mean empty.
        self.wait_editor_fingerprint(app, fingerprint_text("\n"), self.ui_timeout)
        return fingerprint_text("")

    def guard_dialog(
        self,
        app: RunningApp,
        heading: str,
        button_names: dict[str, str],
        button_automation_ids: dict[str, str],
        timeout: float | None = None,
    ) -> dict[str, Any]:
        """One in-window guard card (`ui/notices.rs` `guard_card`): its decisions.

        The heading Text names the card's kind. Each decision is a Button with
        its own AutomationId and label; `button_names` and
        `button_automation_ids` share their keys.
        """
        last_failure_type: str | None = None

        def locate() -> dict[str, Any] | None:
            nonlocal last_failure_type
            if app.process.poll() is not None:
                raise HarnessFailure("PROCESS_EXITED_BEFORE_GUARD")
            try:
                if self.control_by_name(
                    app.hwnd, heading, "Text", "GUARD_CARD_UIA_CONTRACT_MISMATCH"
                ) is None:
                    return None
                buttons = {}
                for decision, automation_id in button_automation_ids.items():
                    button = self.control_by_id(
                        app.hwnd,
                        automation_id,
                        "Button",
                        "GUARD_BUTTON_UIA_CONTRACT_MISMATCH",
                        expected_name=button_names[decision],
                    )
                    if button is None:
                        return None
                    buttons[decision] = button
                return buttons
            except HarnessFailure:
                raise
            except Exception as error:
                last_failure_type = safe_exception_name(error)
                return None

        try:
            return wait_until(
                locate,
                self.ui_timeout if timeout is None else timeout,
                "GUARD_CARD_UIA_TIMEOUT",
            )
        except HarnessFailure as error:
            if error.code == "GUARD_CARD_UIA_TIMEOUT" and last_failure_type is not None:
                raise HarnessFailure(error.code, last_failure_type) from None
            raise

    def lifecycle_dialog(self, app: RunningApp, timeout: float | None = None) -> dict[str, Any]:
        """The dirty tab's close guard card and its decisions."""
        return self.guard_dialog(
            app, GUARD_HEADING, GUARD_BUTTON_NAMES, GUARD_BUTTON_AUTOMATION_IDS, timeout
        )

    def click_lifecycle_decision(self, app: RunningApp, name: str) -> None:
        button = self.lifecycle_dialog(app)[name]
        self.click_control(button, LIFECYCLE_CLICK_FAILURE_CODES[name])

    def quit_dialog(self, app: RunningApp, timeout: float | None = None) -> dict[str, Any]:
        """The quit guard card (`GuardKind::QuitApp`) of every window close and
        Quit; its Save is Save all, which saves every dirty tab."""
        return self.guard_dialog(
            app,
            QUIT_GUARD_HEADING,
            QUIT_GUARD_BUTTON_NAMES,
            QUIT_GUARD_BUTTON_AUTOMATION_IDS,
            timeout,
        )

    def click_quit_decision(self, app: RunningApp, name: str) -> None:
        button = self.quit_dialog(app)[name]
        self.click_control(button, LIFECYCLE_CLICK_FAILURE_CODES[name])

    def wait_process_exit(self, app: RunningApp, timeout: float | None = None) -> None:
        try:
            returncode = app.process.wait(timeout=timeout or self.ui_timeout)
        except subprocess.TimeoutExpired:
            raise HarnessFailure("PROCESS_EXIT_TIMEOUT") from None
        if returncode != 0:
            raise HarnessFailure("PROCESS_EXIT_NONZERO")

    def close_app(self, app: RunningApp) -> None:
        self.win32.post_close(app.hwnd)
        self.wait_process_exit(app)

    def reap(self, app: RunningApp) -> None:
        try:
            if app.process.poll() is None:
                try:
                    self.win32.post_close(app.hwnd)
                    app.process.wait(timeout=2.0)
                except (HarnessBlocked, HarnessFailure, subprocess.TimeoutExpired):
                    pass
        finally:
            app.process.cleanup()

    def terminate(self, app: RunningApp) -> None:
        self.win32.terminate_process(app.process.pid)
        try:
            app.process.wait(timeout=5.0)
        except subprocess.TimeoutExpired:
            raise HarnessFailure("TERMINATE_PROCESS_WAIT_FAILED") from None

    def cleanup(self) -> None:
        failure: BaseException | None = None
        for process in self.processes:
            try:
                process.cleanup()
            except BaseException as error:
                failure = failure or error
        if failure is not None:
            raise failure

    def wait_file(self, path: Path, expected: Fingerprint, code: str) -> Fingerprint:
        """Wait for `path` to hold `expected`, hashing it every 100 ms: each
        read is a window in which the app's own save competes for the file."""
        last: Fingerprint | None = None

        def matches() -> Fingerprint | None:
            nonlocal last
            try:
                last = sha256_file(path)
            except OSError:
                last = None
                return None
            return last if last == expected else None

        try:
            return wait_until(
                matches,
                self.ui_timeout,
                code,
                interval=FILE_POLL_SECONDS,
                clock=self.clock,
                sleep=self.sleep,
            )
        except HarnessFailure as error:
            if error.code != code:
                raise
            # Only the byte-length relation leaves the harness.
            if last is None:
                relation = "FileUnreadable"
            else:
                difference = last.byte_count - expected.byte_count
                relation = (
                    "FileLonger" if difference > 0
                    else "FileShorter" if difference < 0
                    else "FileSameLength"
                )
            raise HarnessFailure(code, relation) from None

    def wait_editor_fingerprint(
        self,
        app: RunningApp,
        expected: Fingerprint | None,
        timeout: float,
    ) -> tuple[Fingerprint, float]:
        """Wait up to `timeout` for the editor's copied text (to equal `expected`).

        Every nested step (finding the editor, the copy wait) is bounded by
        what is left of `timeout`. The returned milliseconds end when the
        matching read asked the app to copy (`last_editor_sample_at`), so
        they exclude the harness's own clipboard waits after that sample.
        """
        started = self.clock()
        saw_readable_value = False
        last_actual: Fingerprint | None = None
        last_failure_type: str | None = None
        last_failure_code: str | None = None
        matched_at = started

        def matches() -> Fingerprint | None:
            nonlocal saw_readable_value, last_actual, last_failure_type, last_failure_code
            nonlocal matched_at
            self.last_editor_sample_at = None
            try:
                actual = self.read_editor_fingerprint(app)
            except (HarnessBlocked, HarnessFailure) as error:
                if isinstance(error, HarnessFailure) and error.code in {
                    "EDITOR_COPY_TIMEOUT",
                    "SOURCE_EDITOR_UIA_TIMEOUT",
                }:
                    last_failure_type = "HarnessFailure"
                    last_failure_code = error.code
                    return None
                raise
            except Exception as error:
                last_failure_type = safe_exception_name(error)
                last_failure_code = None
                return None
            if actual is None:
                return None
            saw_readable_value = True
            last_actual = actual
            if expected is not None and actual != expected:
                return None
            matched_at = (
                self.clock() if self.last_editor_sample_at is None else self.last_editor_sample_at
            )
            return actual

        timeout_code = "EDITOR_TEXT_TIMEOUT" if expected is None else "EDITOR_EXACT_BYTES_TIMEOUT"
        if expected is not None:
            self.forget_clipboard_text(expected)
        try:
            with self.bounded_by(timeout):
                actual = wait_until(
                    matches, timeout, timeout_code, interval=0.1, clock=self.clock, sleep=self.sleep
                )
        except HarnessFailure as error:
            if error.code != timeout_code:
                raise
            if expected is not None and last_actual is not None:
                # Only the byte-length relation leaves the harness.
                difference = last_actual.byte_count - expected.byte_count
                relation = (
                    "EditorLonger" if difference > 0
                    else "EditorShorter" if difference < 0
                    else "EditorSameLength"
                )
                raise HarnessFailure(timeout_code, relation) from None
            if not saw_readable_value and last_failure_code == "SOURCE_EDITOR_UIA_TIMEOUT":
                # The editor control never appeared: keep that locatable code.
                raise HarnessFailure("SOURCE_EDITOR_UIA_TIMEOUT") from None
            raise HarnessFailure("EDITOR_TEXT_TIMEOUT", last_failure_type or "") from None
        return actual, (matched_at - started) * 1000

    def source_editor_has_focus(self, app: RunningApp) -> bool:
        try:
            editor = self.control_by_name(
                app.hwnd, EDITOR_NAME, "Edit", "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH"
            )
            return editor is not None and bool(editor.has_keyboard_focus())
        except HarnessFailure:
            raise
        except Exception as error:
            raise HarnessFailure(
                "SOURCE_EDITOR_FOCUS_QUERY_FAILED", safe_exception_name(error)
            ) from None

    def require_source_editor_focus(self, app: RunningApp, failure_code: str) -> None:
        wait_until(
            lambda: self.source_editor_has_focus(app),
            self.ui_timeout,
            failure_code,
            interval=0.025,
        )
