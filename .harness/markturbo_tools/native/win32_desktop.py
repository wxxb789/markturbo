"""Win32 desktop, session, window observation, and input operations."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import ntpath
import os
import struct
import sys
import time
from typing import Any

from .runtime import HarnessBlocked, HarnessFailure, SecurityContext, count, wait_until
from .win32_job import ProcessApi


# The app's own class (`nsh-platform-windows` `window.rs`), the WebView2 host
# popup pair, and the Windows dialog class. `window_facts` maps them to fixed
# categories: a class name is a free-form string and an image is a local path.
NSH_WINDOW_CLASS = "NshWindow"
WEBVIEW2_POPUP_CLASS = "Chrome_WidgetWin_1"
WEBVIEW2_POPUP_PROCESS_IMAGE = "msedgewebview2.exe"
MARKTURBO_PROCESS_IMAGE = "markturbo.exe"
WINDOW_FACT_CATEGORIES = frozenset({"webview2_popup", "dialog", "app_window", "unknown"})
PROCESS_IMAGE_FACT_CATEGORIES = frozenset({"markturbo", "msedgewebview2", "other"})
TASK_DIALOG_CLASS = "#32770"
TASK_DIALOG_BUTTON_CLASS = "CCPushButton"
WM_CLOSE = 0x0010
GW_OWNER = 4
# `GetClassNameW`'s documented maximum class name, and a capacity above every
# executable path's length.
WINDOW_CLASS_CAPACITY = 256
PROCESS_IMAGE_CAPACITY = 32768
SW_RESTORE = 9
VK_CONTROL = 0x11
VK_MENU = 0x12
VK_A = 0x41
VK_B = 0x42
VK_BACK = 0x08
VK_C = 0x43
VK_ESCAPE = 0x1B
VK_RETURN = 0x0D
VK_Z = 0x5A
VK_S = 0x53
VK_W = 0x57
KEYEVENTF_KEYUP = 0x0002
KEYEVENTF_UNICODE = 0x0004
INPUT_MOUSE = 0
INPUT_KEYBOARD = 1
MOUSEEVENTF_LEFTDOWN = 0x0002
MOUSEEVENTF_LEFTUP = 0x0004
PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
PROCESS_TERMINATE = 0x0001
TOKEN_QUERY = 0x0008
TOKEN_INTEGRITY_LEVEL = 25
DESKTOP_READOBJECTS = 0x0001
DESKTOP_SWITCHDESKTOP = 0x0100
UOI_NAME = 2
WTS_CONNECT_STATE = 8
WTS_ACTIVE = 0
ES_CONTINUOUS = 0x80000000
ES_SYSTEM_REQUIRED = 0x00000001
ES_DISPLAY_REQUIRED = 0x00000002
# The one wait for the OS to hand the main window the foreground. Longer waits
# do not help: a refused activation stays refused until the session changes.
FOREGROUND_TIMEOUT_SECONDS = 3.0
# Frames a focus change takes to reach the window's keymap (`focus_editor`).
FOCUS_SETTLE_FRAMES = 2
# How long a run waits for the operator to give the session a foreground
# window back (`Win32.require_foreground`), and what it asks them.
FOREGROUND_RECOVERY_SECONDS = 30.0
FOREGROUND_RECOVERY_PROMPT = (
    "No window has the foreground: restore the Remote Desktop window to continue "
    f"(waiting up to {FOREGROUND_RECOVERY_SECONDS:.0f} s)."
)


class GUITHREADINFO(ctypes.Structure):
    _fields_ = [
        ("cbSize", wt.DWORD), ("flags", wt.DWORD),
        ("hwndActive", wt.HWND), ("hwndFocus", wt.HWND),
        ("hwndCapture", wt.HWND), ("hwndMenuOwner", wt.HWND),
        ("hwndMoveSize", wt.HWND), ("hwndCaret", wt.HWND),
        ("rcCaret", wt.RECT),
    ]


class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wt.LONG),
        ("dy", wt.LONG),
        ("mouseData", wt.DWORD),
        ("dwFlags", wt.DWORD),
        ("time", wt.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wt.WORD),
        ("wScan", wt.WORD),
        ("dwFlags", wt.DWORD),
        ("time", wt.DWORD),
        ("dwExtraInfo", ctypes.c_size_t),
    ]


class HARDWAREINPUT(ctypes.Structure):
    _fields_ = [("uMsg", wt.DWORD), ("wParamL", wt.WORD), ("wParamH", wt.WORD)]


class INPUT_UNION(ctypes.Union):
    _fields_ = [("mi", MOUSEINPUT), ("ki", KEYBDINPUT), ("hi", HARDWAREINPUT)]


class INPUT(ctypes.Structure):
    _anonymous_ = ("value",)
    _fields_ = [("type", wt.DWORD), ("value", INPUT_UNION)]


class SID_AND_ATTRIBUTES(ctypes.Structure):
    _fields_ = [("Sid", wt.LPVOID), ("Attributes", wt.DWORD)]


class TOKEN_MANDATORY_LABEL_STRUCT(ctypes.Structure):
    _fields_ = [("Label", SID_AND_ATTRIBUTES)]


def window_fact_category(class_name: str | None, process_image: str | None) -> str:
    """The fixed category of one extra top-level window.

    The WebView2 popup is the class and the process image together; a dialog
    or the app's own class stands alone; any other class string -- the OS
    accepts arbitrary ones -- is unknown.
    """
    if class_name == WEBVIEW2_POPUP_CLASS and process_image == WEBVIEW2_POPUP_PROCESS_IMAGE:
        return "webview2_popup"
    if class_name == TASK_DIALOG_CLASS:
        return "dialog"
    if class_name == NSH_WINDOW_CLASS:
        return "app_window"
    return "unknown"


def process_image_category(process_image: str | None) -> str:
    """The application family of one process image's executable base name."""
    if process_image == MARKTURBO_PROCESS_IMAGE:
        return "markturbo"
    if process_image == WEBVIEW2_POPUP_PROCESS_IMAGE:
        return "msedgewebview2"
    return "other"


class Win32(ProcessApi):
    def __init__(self) -> None:
        self.kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        self.user32 = ctypes.WinDLL("user32", use_last_error=True)
        self.ntdll = ctypes.WinDLL("ntdll", use_last_error=True)
        self.wtsapi32 = ctypes.WinDLL("wtsapi32", use_last_error=True)
        self.advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
        self._declare()

    def _declare(self) -> None:
        self.kernel32.GetCurrentProcess.restype = wt.HANDLE
        self.kernel32.GetCurrentThreadId.restype = wt.DWORD
        self.kernel32.ProcessIdToSessionId.argtypes = [wt.DWORD, ctypes.POINTER(wt.DWORD)]
        self.kernel32.ProcessIdToSessionId.restype = wt.BOOL
        self.kernel32.OpenProcess.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
        self.kernel32.OpenProcess.restype = wt.HANDLE
        self.kernel32.QueryFullProcessImageNameW.argtypes = [
            wt.HANDLE,
            wt.DWORD,
            wt.LPWSTR,
            ctypes.POINTER(wt.DWORD),
        ]
        self.kernel32.QueryFullProcessImageNameW.restype = wt.BOOL
        self.kernel32.CloseHandle.argtypes = [wt.HANDLE]
        self.kernel32.CloseHandle.restype = wt.BOOL
        self.kernel32.WTSGetActiveConsoleSessionId.restype = wt.DWORD
        self.kernel32.IsWow64Process2.argtypes = [
            wt.HANDLE,
            ctypes.POINTER(wt.WORD),
            ctypes.POINTER(wt.WORD),
        ]
        self.kernel32.IsWow64Process2.restype = wt.BOOL
        self.kernel32.TerminateProcess.argtypes = [wt.HANDLE, wt.UINT]
        self.kernel32.TerminateProcess.restype = wt.BOOL
        self._declare_job_api()
        self.kernel32.SetThreadExecutionState.argtypes = [wt.DWORD]
        self.kernel32.SetThreadExecutionState.restype = wt.DWORD

        self.ntdll.RtlGetVersion.argtypes = [wt.LPVOID]
        self.ntdll.RtlGetVersion.restype = wt.LONG

        self.advapi32.OpenProcessToken.argtypes = [wt.HANDLE, wt.DWORD, ctypes.POINTER(wt.HANDLE)]
        self.advapi32.OpenProcessToken.restype = wt.BOOL
        self.advapi32.GetTokenInformation.argtypes = [
            wt.HANDLE,
            ctypes.c_int,
            wt.LPVOID,
            wt.DWORD,
            ctypes.POINTER(wt.DWORD),
        ]
        self.advapi32.GetTokenInformation.restype = wt.BOOL
        self.advapi32.GetSidSubAuthorityCount.argtypes = [wt.LPVOID]
        self.advapi32.GetSidSubAuthorityCount.restype = ctypes.POINTER(ctypes.c_ubyte)
        self.advapi32.GetSidSubAuthority.argtypes = [wt.LPVOID, wt.DWORD]
        self.advapi32.GetSidSubAuthority.restype = ctypes.POINTER(wt.DWORD)

        self.wtsapi32.WTSQuerySessionInformationW.argtypes = [
            wt.HANDLE,
            wt.DWORD,
            ctypes.c_int,
            ctypes.POINTER(wt.LPWSTR),
            ctypes.POINTER(wt.DWORD),
        ]
        self.wtsapi32.WTSQuerySessionInformationW.restype = wt.BOOL
        self.wtsapi32.WTSFreeMemory.argtypes = [wt.LPVOID]

        self.user32.OpenInputDesktop.argtypes = [wt.DWORD, wt.BOOL, wt.DWORD]
        self.user32.OpenInputDesktop.restype = wt.HANDLE
        self.user32.GetThreadDesktop.argtypes = [wt.DWORD]
        self.user32.GetThreadDesktop.restype = wt.HANDLE
        self.user32.GetUserObjectInformationW.argtypes = [
            wt.HANDLE,
            ctypes.c_int,
            wt.LPVOID,
            wt.DWORD,
            ctypes.POINTER(wt.DWORD),
        ]
        self.user32.GetUserObjectInformationW.restype = wt.BOOL
        self.user32.SwitchDesktop.argtypes = [wt.HANDLE]
        self.user32.SwitchDesktop.restype = wt.BOOL
        self.user32.CloseDesktop.argtypes = [wt.HANDLE]
        self.user32.CloseDesktop.restype = wt.BOOL
        self.user32.ShowWindow.argtypes = [wt.HWND, ctypes.c_int]
        self.user32.ShowWindow.restype = wt.BOOL
        self.user32.IsIconic.argtypes = [wt.HWND]
        self.user32.IsIconic.restype = wt.BOOL
        self.user32.SetForegroundWindow.argtypes = [wt.HWND]
        self.user32.SetForegroundWindow.restype = wt.BOOL
        self.user32.BringWindowToTop.argtypes = [wt.HWND]
        self.user32.BringWindowToTop.restype = wt.BOOL
        self.user32.GetForegroundWindow.restype = wt.HWND
        self.user32.GetGUIThreadInfo.argtypes = [wt.DWORD, ctypes.POINTER(GUITHREADINFO)]
        self.user32.GetGUIThreadInfo.restype = wt.BOOL
        self.user32.IsChild.argtypes = [wt.HWND, wt.HWND]
        self.user32.IsChild.restype = wt.BOOL
        self.user32.IsWindow.argtypes = [wt.HWND]
        self.user32.IsWindow.restype = wt.BOOL
        self.user32.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
        self.user32.SetCursorPos.restype = wt.BOOL
        self._enum_windows_proc = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
        self.user32.EnumWindows.argtypes = [self._enum_windows_proc, wt.LPARAM]
        self.user32.EnumWindows.restype = wt.BOOL
        self.user32.GetWindow.argtypes = [wt.HWND, wt.UINT]
        self.user32.GetWindow.restype = wt.HWND
        self.user32.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
        self.user32.GetWindowThreadProcessId.restype = wt.DWORD
        self.user32.IsWindowVisible.argtypes = [wt.HWND]
        self.user32.IsWindowVisible.restype = wt.BOOL
        self.user32.GetClassNameW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
        self.user32.GetClassNameW.restype = ctypes.c_int
        self.user32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
        self.user32.PostMessageW.restype = wt.BOOL
        self.user32.SendInput.argtypes = [wt.UINT, ctypes.POINTER(INPUT), ctypes.c_int]
        self.user32.SendInput.restype = wt.UINT

    def windows_version(self) -> tuple[int, int, int]:
        class RTL_OSVERSIONINFOEXW(ctypes.Structure):
            _fields_ = [
                ("dwOSVersionInfoSize", wt.DWORD),
                ("dwMajorVersion", wt.DWORD),
                ("dwMinorVersion", wt.DWORD),
                ("dwBuildNumber", wt.DWORD),
                ("dwPlatformId", wt.DWORD),
                ("szCSDVersion", wt.WCHAR * 128),
                ("wServicePackMajor", wt.WORD),
                ("wServicePackMinor", wt.WORD),
                ("wSuiteMask", wt.WORD),
                ("wProductType", ctypes.c_ubyte),
                ("wReserved", ctypes.c_ubyte),
            ]

        version = RTL_OSVERSIONINFOEXW()
        version.dwOSVersionInfoSize = ctypes.sizeof(version)
        if self.ntdll.RtlGetVersion(ctypes.byref(version)) != 0:
            raise HarnessFailure("WINDOWS_VERSION_QUERY_FAILED")
        return version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber

    def native_machine(self) -> int:
        process_machine = wt.WORD()
        native_machine = wt.WORD()
        if not self.kernel32.IsWow64Process2(
            self.kernel32.GetCurrentProcess(),
            ctypes.byref(process_machine),
            ctypes.byref(native_machine),
        ):
            raise HarnessFailure("NATIVE_ARCHITECTURE_QUERY_FAILED")
        return int(native_machine.value)

    def process_session_id(self, pid: int) -> int:
        session = wt.DWORD()
        if not self.kernel32.ProcessIdToSessionId(pid, ctypes.byref(session)):
            raise HarnessBlocked("PROCESS_SESSION_QUERY_FAILED")
        return int(session.value)

    def process_integrity_rid(self, pid: int) -> int:
        process = self.kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
        if not process:
            raise HarnessBlocked("PROCESS_TOKEN_OPEN_FAILED")
        token = wt.HANDLE()
        try:
            if not self.advapi32.OpenProcessToken(process, TOKEN_QUERY, ctypes.byref(token)):
                raise HarnessBlocked("PROCESS_TOKEN_OPEN_FAILED")
            needed = wt.DWORD()
            self.advapi32.GetTokenInformation(
                token, TOKEN_INTEGRITY_LEVEL, None, 0, ctypes.byref(needed)
            )
            if needed.value == 0:
                raise HarnessBlocked("PROCESS_INTEGRITY_QUERY_FAILED")
            buffer = ctypes.create_string_buffer(needed.value)
            if not self.advapi32.GetTokenInformation(
                token,
                TOKEN_INTEGRITY_LEVEL,
                buffer,
                needed,
                ctypes.byref(needed),
            ):
                raise HarnessBlocked("PROCESS_INTEGRITY_QUERY_FAILED")
            label = ctypes.cast(buffer, ctypes.POINTER(TOKEN_MANDATORY_LABEL_STRUCT)).contents
            count = self.advapi32.GetSidSubAuthorityCount(label.Label.Sid)
            if not count or count.contents.value == 0:
                raise HarnessBlocked("PROCESS_INTEGRITY_QUERY_FAILED")
            rid = self.advapi32.GetSidSubAuthority(
                label.Label.Sid, count.contents.value - 1
            )
            if not rid:
                raise HarnessBlocked("PROCESS_INTEGRITY_QUERY_FAILED")
            return int(rid.contents.value)
        finally:
            if token:
                self.kernel32.CloseHandle(token)
            self.kernel32.CloseHandle(process)

    def security_context(self, pid: int) -> SecurityContext:
        rid = self.process_integrity_rid(pid)
        return SecurityContext(self.process_session_id(pid), rid, integrity_name(rid))

    def wts_state(self, session_id: int) -> int:
        buffer = wt.LPWSTR()
        size = wt.DWORD()
        if not self.wtsapi32.WTSQuerySessionInformationW(
            None,
            session_id,
            WTS_CONNECT_STATE,
            ctypes.byref(buffer),
            ctypes.byref(size),
        ):
            raise HarnessBlocked("WTS_STATE_QUERY_FAILED")
        try:
            if size.value < ctypes.sizeof(wt.DWORD):
                raise HarnessBlocked("WTS_STATE_QUERY_FAILED")
            return ctypes.cast(buffer, ctypes.POINTER(wt.DWORD)).contents.value
        finally:
            self.wtsapi32.WTSFreeMemory(buffer)

    def desktop_name(self, desktop: int) -> str:
        needed = wt.DWORD()
        self.user32.GetUserObjectInformationW(desktop, UOI_NAME, None, 0, ctypes.byref(needed))
        if needed.value == 0:
            raise HarnessBlocked("INPUT_DESKTOP_NAME_FAILED")
        buffer = ctypes.create_unicode_buffer(needed.value // ctypes.sizeof(wt.WCHAR))
        if not self.user32.GetUserObjectInformationW(
            desktop, UOI_NAME, buffer, needed, ctypes.byref(needed)
        ):
            raise HarnessBlocked("INPUT_DESKTOP_NAME_FAILED")
        return buffer.value

    def input_desktop(self) -> tuple[str, str]:
        desktop = self.user32.OpenInputDesktop(
            0, False, DESKTOP_READOBJECTS | DESKTOP_SWITCHDESKTOP
        )
        if not desktop:
            raise HarnessBlocked("INPUT_DESKTOP_UNAVAILABLE")
        try:
            input_name = self.desktop_name(desktop)
            if not self.user32.SwitchDesktop(desktop):
                raise HarnessBlocked("INPUT_DESKTOP_LOCKED")
        finally:
            self.user32.CloseDesktop(desktop)
        thread_desktop = self.user32.GetThreadDesktop(self.kernel32.GetCurrentThreadId())
        if not thread_desktop:
            raise HarnessBlocked("THREAD_DESKTOP_UNAVAILABLE")
        thread_name = self.desktop_name(thread_desktop)
        if input_name.casefold() != "default" or thread_name.casefold() != input_name.casefold():
            raise HarnessBlocked("INPUT_DESKTOP_MISMATCH")
        return input_name, thread_name

    def keep_display_awake(self) -> None:
        """Keep the display and system on for this thread until `allow_display_sleep`."""
        if not self.kernel32.SetThreadExecutionState(
            ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
        ):
            raise HarnessBlocked("EXECUTION_STATE_REQUEST_FAILED")

    def allow_display_sleep(self) -> None:
        self.kernel32.SetThreadExecutionState(ES_CONTINUOUS)

    def interactive_session_blocker(self) -> HarnessBlocked | None:
        """Re-sample what the preflight proved: an active session on the Default desktop.

        A lost foreground is the symptom; a disconnected or locked session is
        the cause worth reporting.
        """
        try:
            if self.wts_state(self.process_session_id(os.getpid())) != WTS_ACTIVE:
                return HarnessBlocked("SESSION_NOT_ACTIVE")
            self.input_desktop()
        except HarnessBlocked as error:
            return error
        except (HarnessFailure, OSError):
            return None
        return None

    # The foreground waits read these; tests replace them on an instance.
    def clock(self) -> float:
        return time.perf_counter()

    def sleep(self, seconds: float) -> None:
        time.sleep(seconds)

    def wait_foreground_recovery(self) -> None:
        """Ask the operator once to give the session a foreground window back
        and wait for any window to hold it. Raise
        `FOREGROUND_PERMISSION_DENIED` when none returns within
        `FOREGROUND_RECOVERY_SECONDS`. Never activates: the caller decides
        what the restored foreground means."""
        print(FOREGROUND_RECOVERY_PROMPT, file=sys.stderr, flush=True)
        try:
            wait_until(
                lambda: int(self.user32.GetForegroundWindow() or 0) != 0,
                FOREGROUND_RECOVERY_SECONDS,
                "FOREGROUND_RECOVERY_TIMEOUT",
                interval=0.1,
                clock=self.clock,
                sleep=self.sleep,
            )
        except HarnessFailure:
            raise HarnessBlocked("FOREGROUND_PERMISSION_DENIED") from None
        count("foreground_recoveries")

    def require_foreground(self, hwnd: int, timeout: float = FOREGROUND_TIMEOUT_SECONDS) -> None:
        """Make `hwnd` the foreground window within at most `FOREGROUND_TIMEOUT_SECONDS`.

        A caller's longer `timeout` is capped: the foreground has one timeout.
        A window already in the foreground is left as it is. When no window
        has the foreground at all (a minimized Remote Desktop client stops
        the remote session's input), the operator is asked once on the
        console to restore it; once any window has the foreground again,
        within `FOREGROUND_RECOVERY_SECONDS`, the activation is retried once
        and counted in `foreground_recoveries`. Another window holding the
        foreground blocks at once.
        """
        if int(self.user32.GetForegroundWindow() or 0) == hwnd:
            return
        try:
            self._activate(hwnd, min(timeout, FOREGROUND_TIMEOUT_SECONDS))
        except HarnessBlocked as error:
            if (
                error.code != "FOREGROUND_PERMISSION_DENIED"
                or error.diagnostics.get("foreground_hwnd") != 0
            ):
                raise
            try:
                self.wait_foreground_recovery()
            except HarnessBlocked:
                raise error from None
            self._activate(hwnd, min(timeout, FOREGROUND_TIMEOUT_SECONDS))

    def _restore_if_minimized(self, hwnd: int) -> bool:
        """Restore a minimized window only: `SW_RESTORE` also un-maximizes a
        maximized one, which moves every control."""
        if not self.user32.IsIconic(hwnd):
            return False
        return bool(self.user32.ShowWindow(hwnd, SW_RESTORE))

    def _activate(self, hwnd: int, timeout: float) -> None:
        self._restore_if_minimized(hwnd)
        self.user32.BringWindowToTop(hwnd)
        self.user32.SetForegroundWindow(hwnd)
        if int(self.user32.GetForegroundWindow() or 0) == hwnd:
            return
        try:
            self.send_inputs([key_input(VK_MENU, False), key_input(VK_MENU, True)])
        except HarnessFailure:
            try:
                self.send_inputs([key_input(VK_MENU, True)])
            except HarnessFailure:
                pass
        show_window = self._restore_if_minimized(hwnd)
        bring_to_top = bool(self.user32.BringWindowToTop(hwnd))
        set_foreground = bool(self.user32.SetForegroundWindow(hwnd))
        foreground = int(self.user32.GetForegroundWindow() or 0)
        if foreground == hwnd:
            return
        deadline = self.clock() + timeout
        attempts = 0
        while self.clock() < deadline:
            attempts += 1
            foreground = int(self.user32.GetForegroundWindow() or 0)
            if foreground == hwnd:
                return
            show_window = self._restore_if_minimized(hwnd)
            bring_to_top = bool(self.user32.BringWindowToTop(hwnd))
            set_foreground = bool(self.user32.SetForegroundWindow(hwnd))
            self.sleep(0.025)
        diagnostics: dict[str, int | bool] = {
            "requested_hwnd": hwnd,
            "foreground_hwnd": foreground,
            "show_window_return": show_window,
            "bring_to_top_return": bring_to_top,
            "set_foreground_return": set_foreground,
            "foreground_attempts": attempts,
        }
        cause = self.interactive_session_blocker()
        code = "FOREGROUND_PERMISSION_DENIED" if cause is None else cause.code
        raise HarnessBlocked(code, diagnostics=diagnostics)

    def foreground_focus(self, hwnd: int) -> int:
        """Observe OS keyboard ownership, not UIA's logical control focus."""
        if self.user32.GetForegroundWindow() != hwnd:
            return 0
        info = GUITHREADINFO(cbSize=ctypes.sizeof(GUITHREADINFO))
        if not self.user32.GetGUIThreadInfo(0, ctypes.byref(info)):
            raise HarnessFailure("NATIVE_FOCUS_QUERY_FAILED")
        return int(info.hwndFocus or 0)

    def foreground_window(self) -> int:
        return int(self.user32.GetForegroundWindow() or 0)

    def task_dialogs(self, process_id: int, owner_hwnd: int | None = None) -> list[int]:
        """Visible task dialogs (`#32770`) of `process_id`.

        nsh 0.9.0 gives the IFileSaveDialog the focused visible window as its
        owner (`presenting::window_for`), so a picker is found by its
        process. `owner_hwnd` narrows the search to one owner, for the
        nested dialog the picker itself owns (its overwrite confirmation).
        """
        dialogs: list[int] = []
        failure_code: str | None = None

        @self._enum_windows_proc
        def collect(hwnd: int, _lparam: int) -> bool:
            nonlocal failure_code
            if (
                owner_hwnd is not None
                and int(self.user32.GetWindow(hwnd, GW_OWNER) or 0) != owner_hwnd
            ):
                return True
            process = wt.DWORD()
            if not self.user32.GetWindowThreadProcessId(hwnd, ctypes.byref(process)):
                # A window destroyed during enumeration has no process: skip
                # it, the caller's poll re-enumerates. PID 0 is the idle
                # process; no real window has it.
                return True
            if process.value == 0:
                return True
            if process.value != process_id or not self.user32.IsWindowVisible(hwnd):
                return True
            class_name = ctypes.create_unicode_buffer(256)
            if not self.user32.GetClassNameW(hwnd, class_name, len(class_name)):
                if not self.user32.IsWindow(hwnd):
                    return True
                failure_code = "TASK_DIALOG_CLASS_QUERY_FAILED"
                return False
            if class_name.value == TASK_DIALOG_CLASS:
                dialogs.append(int(hwnd))
            return True

        if not self.user32.EnumWindows(collect, 0) and failure_code is None:
            raise HarnessFailure("TASK_DIALOG_ENUM_FAILED")
        if failure_code is not None:
            raise HarnessFailure(failure_code)
        return dialogs

    def visible_top_level_windows(self, process_ids: tuple[int, ...]) -> tuple[int, ...]:
        owned_processes = frozenset(process_id for process_id in process_ids if process_id > 0)
        if not owned_processes:
            raise HarnessFailure("PROCESS_JOB_EMPTY")
        handles: list[int] = []

        @self._enum_windows_proc
        def collect(hwnd: int, _lparam: int) -> bool:
            if not self.user32.IsWindowVisible(hwnd):
                return True
            process = wt.DWORD()
            if not self.user32.GetWindowThreadProcessId(hwnd, ctypes.byref(process)):
                # A window destroyed during enumeration has no process; the
                # caller's next poll sees the remaining windows.
                return True
            if process.value == 0:
                return True
            if process.value in owned_processes:
                handles.append(int(hwnd))
            return True

        if not self.user32.EnumWindows(collect, 0):
            raise HarnessFailure("APP_WINDOW_ENUM_FAILED")
        return tuple(handles)

    def window_facts(self, hwnd: int, main_hwnd: int) -> dict[str, Any]:
        """Content-free identity of one extra top-level window.

        Its class and process image are mapped to fixed categories; the raw
        class name and image path never leave this method. Titles are never
        read: they can contain document names.
        """
        process = wt.DWORD()
        pid = (
            int(process.value)
            if self.user32.GetWindowThreadProcessId(hwnd, ctypes.byref(process))
            else None
        )
        class_buffer = ctypes.create_unicode_buffer(WINDOW_CLASS_CAPACITY)
        class_name = (
            class_buffer.value
            if self.user32.GetClassNameW(hwnd, class_buffer, len(class_buffer))
            else None
        )
        owner = int(self.user32.GetWindow(hwnd, GW_OWNER) or 0)
        image = self.process_image_name(pid) if pid is not None else None
        return {
            "category": window_fact_category(class_name, image),
            "owned_by_main": owner == main_hwnd,
            "process_image": process_image_category(image),
        }

    def process_image_name(self, pid: int) -> str | None:
        """A process's executable file name alone; None when it is unreadable."""
        process = self.kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, pid)
        if not process:
            return None
        try:
            capacity = wt.DWORD(PROCESS_IMAGE_CAPACITY)
            buffer = ctypes.create_unicode_buffer(capacity.value)
            if not self.kernel32.QueryFullProcessImageNameW(
                process, 0, buffer, ctypes.byref(capacity)
            ):
                return None
            return ntpath.basename(buffer.value)
        finally:
            self.kernel32.CloseHandle(process)

    def post_close(self, hwnd: int) -> None:
        if not self.user32.PostMessageW(hwnd, WM_CLOSE, 0, 0):
            raise HarnessFailure("WM_CLOSE_POST_FAILED")

    def send_inputs(self, inputs: list[INPUT]) -> None:
        if not inputs:
            return
        array = (INPUT * len(inputs))(*inputs)
        sent = self.user32.SendInput(len(array), array, ctypes.sizeof(INPUT))
        if sent != len(array):
            raise HarnessFailure("SENDINPUT_INCOMPLETE")

    def send_shortcut(self, hwnd: int, key: int) -> None:
        self.send_shortcuts(hwnd, (key,))

    def wait_frames(self, frames: int = FOCUS_SETTLE_FRAMES) -> None:
        """Wait for `frames` display frames: nsh hands the key bindings of a
        focus change to the window with the next frame's batch."""
        for _ in range(frames):
            try:
                failed = ctypes.WinDLL("dwmapi").DwmFlush() != 0
            except OSError:
                failed = True
            if failed:
                # Composition is off (a locked or remote session): one
                # frame's time, as nsh's own test agent waits.
                time.sleep(1 / 60)

    def send_shortcuts(self, hwnd: int, keys: tuple[int, ...]) -> None:
        """Press each of `keys` in turn with Ctrl held, as one SendInput batch:
        no other input can land between them."""
        self.require_foreground(hwnd)
        inputs = [key_input(VK_CONTROL, False)]
        for key in keys:
            inputs.extend((key_input(key, False), key_input(key, True)))
        inputs.append(key_input(VK_CONTROL, True))
        self.send_inputs(inputs)

    def send_key(self, hwnd: int, key: int) -> None:
        self.require_foreground(hwnd)
        self.send_inputs([key_input(key, False), key_input(key, True)])

    def move_cursor(self, x: int, y: int) -> None:
        if not self.user32.SetCursorPos(x, y):
            raise HarnessFailure("SET_CURSOR_POS_FAILED")

    def click_at(self, x: int, y: int) -> None:
        self.move_cursor(x, y)
        self.send_inputs([mouse_input(MOUSEEVENTF_LEFTDOWN), mouse_input(MOUSEEVENTF_LEFTUP)])

    def press_and_hold(self, hwnd: int, x: int, y: int, seconds: float) -> None:
        """Hold the primary button at a screen point: a real pointer hold."""
        self.require_foreground(hwnd)
        self.move_cursor(x, y)
        self.send_inputs([mouse_input(MOUSEEVENTF_LEFTDOWN)])
        try:
            time.sleep(seconds)
        finally:
            self.send_inputs([mouse_input(MOUSEEVENTF_LEFTUP)])

    def send_unicode(self, hwnd: int, text: str) -> None:
        self.require_foreground(hwnd)
        units = struct.unpack(f"<{len(text.encode('utf-16-le')) // 2}H", text.encode("utf-16-le"))
        inputs: list[INPUT] = []
        for unit in units:
            inputs.extend((unicode_input(unit, False), unicode_input(unit, True)))
        self.send_inputs(inputs)

    def terminate_process(self, pid: int) -> None:
        process = self.kernel32.OpenProcess(PROCESS_TERMINATE, False, pid)
        if not process:
            raise HarnessFailure("TERMINATE_PROCESS_OPEN_FAILED")
        try:
            if not self.kernel32.TerminateProcess(process, 0xDEAD):
                raise HarnessFailure("TERMINATE_PROCESS_FAILED")
        finally:
            self.kernel32.CloseHandle(process)


def key_input(key: int, key_up: bool) -> INPUT:
    flags = KEYEVENTF_KEYUP if key_up else 0
    return INPUT(type=INPUT_KEYBOARD, ki=KEYBDINPUT(key, 0, flags, 0, 0))


def mouse_input(flags: int) -> INPUT:
    return INPUT(type=INPUT_MOUSE, mi=MOUSEINPUT(0, 0, 0, flags, 0, 0))


def unicode_input(unit: int, key_up: bool) -> INPUT:
    flags = KEYEVENTF_UNICODE | (KEYEVENTF_KEYUP if key_up else 0)
    return INPUT(type=INPUT_KEYBOARD, ki=KEYBDINPUT(0, unit, flags, 0, 0))


def integrity_name(rid: int) -> str:
    if rid < 0x1000:
        return "untrusted"
    if rid < 0x2000:
        return "low"
    if rid < 0x2100:
        return "medium"
    if rid < 0x3000:
        return "medium-plus"
    if rid < 0x4000:
        return "high"
    if rid < 0x5000:
        return "system"
    return "protected"
