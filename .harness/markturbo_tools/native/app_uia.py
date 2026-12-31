"""UI Automation lookup, readiness, and input for a running app window."""

from __future__ import annotations

import time
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .runtime import HarnessFailure, SecurityContext, count, safe_exception_name, wait_until
from .win32 import (
    FOREGROUND_TIMEOUT_SECONDS,
    MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP,
    LaunchSpec,
    OwnedProcess,
    Win32,
    mouse_input,
)


# How the nsh 0.12.0 UI appears in Windows UI Automation. Verified against the
# nsh-platform-windows 0.9.0 crate source; native acceptance re-proves it on
# 0.12.0:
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


@dataclass
class RunningApp:
    process: OwnedProcess
    window: Any
    hwnd: int
    spec: LaunchSpec
    security_context: SecurityContext
    app_log_path: Path


class AppControls:
    def __init__(
        self,
        ui_timeout: float,
        win32: Win32,
        uia_element_info_class: Any,
        uia_wrapper_class: Any,
        iuia_class: Any,
    ) -> None:
        self.ui_timeout = ui_timeout
        self.win32 = win32
        self.uia_element_info_class = uia_element_info_class
        self.uia_wrapper_class = uia_wrapper_class
        self.iuia_class = iuia_class

    def clock(self) -> float:
        return time.perf_counter()

    def sleep(self, seconds: float) -> None:
        time.sleep(seconds)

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
        except HarnessFailure:
            raise
        except Exception as error:
            raise HarnessFailure(query_failure_code, safe_exception_name(error)) from None
