"""Windows platform and process control for the native acceptance harnesses.

The `ctypes` kernel/user32 surface, process creation and cleanup, the
clipboard API, input synthesis, and the window and process category helpers.
The app page object lives in `app`, and one run's lifecycle in `lifecycle`.
"""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import itertools
import math
import ntpath
import os
import shutil
import struct
import subprocess
import sys
import time
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .runtime import (
    HarnessBlocked,
    HarnessFailure,
    SecurityContext,
    count,
    safe_exception_name,
    wait_until,
)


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
CF_UNICODETEXT = 13
GMEM_MOVEABLE = 0x0002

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
JOB_OBJECT_BASIC_PROCESS_ID_LIST = 3
ERROR_MORE_DATA = 234
TOKEN_QUERY = 0x0008
TOKEN_INTEGRITY_LEVEL = 25
DESKTOP_READOBJECTS = 0x0001
DESKTOP_SWITCHDESKTOP = 0x0100
UOI_NAME = 2
WTS_CONNECT_STATE = 8
WTS_ACTIVE = 0
WINDOWS_LAUNCH_ERROR_CODES = {
    2: "PROCESS_LAUNCH_FILE_NOT_FOUND",
    3: "PROCESS_LAUNCH_PATH_NOT_FOUND",
    5: "PROCESS_LAUNCH_ACCESS_DENIED",
    193: "PROCESS_LAUNCH_BAD_EXE_FORMAT",
    740: "PROCESS_LAUNCH_ELEVATION_REQUIRED",
}
ISOLATION_CLEANUP_TIMEOUT = 5.0
ISOLATION_CLEANUP_RETRY_INTERVAL = 0.05
PROCESS_CLEANUP_TIMEOUT = 5.0
CREATE_SUSPENDED = 0x00000004
JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000
JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO = 4
JOB_OBJECT_COMPLETION_KEY = 1
WAIT_TIMEOUT = 258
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


class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("PerProcessUserTimeLimit", ctypes.c_int64),
        ("PerJobUserTimeLimit", ctypes.c_int64),
        ("LimitFlags", wt.DWORD),
        ("MinimumWorkingSetSize", ctypes.c_size_t),
        ("MaximumWorkingSetSize", ctypes.c_size_t),
        ("ActiveProcessLimit", wt.DWORD),
        ("Affinity", ctypes.c_size_t),
        ("PriorityClass", wt.DWORD),
        ("SchedulingClass", wt.DWORD),
    ]


class IO_COUNTERS(ctypes.Structure):
    _fields_ = [(name, ctypes.c_uint64) for name in (
        "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
        "ReadTransferCount", "WriteTransferCount", "OtherTransferCount",
    )]


class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("BasicLimitInformation", JOBOBJECT_BASIC_LIMIT_INFORMATION),
        ("IoInfo", IO_COUNTERS),
        ("ProcessMemoryLimit", ctypes.c_size_t),
        ("JobMemoryLimit", ctypes.c_size_t),
        ("PeakProcessMemoryUsed", ctypes.c_size_t),
        ("PeakJobMemoryUsed", ctypes.c_size_t),
    ]


class JOBOBJECT_ASSOCIATE_COMPLETION_PORT(ctypes.Structure):
    _fields_ = [("CompletionKey", wt.LPVOID), ("CompletionPort", wt.HANDLE)]


class JOBOBJECT_BASIC_PROCESS_ID_LIST(ctypes.Structure):
    _fields_ = [
        ("NumberOfAssignedProcesses", wt.DWORD),
        ("NumberOfProcessIdsInList", wt.DWORD),
        ("ProcessIdList", ctypes.c_size_t * 1),
    ]


@dataclass(frozen=True)
class LaunchSpec:
    args: tuple[str, ...]
    cwd: str
    env: dict[str, str]
    stderr_path: Path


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


def launch_failure_code(error: OSError) -> str:
    """Map Win32 launch errors without exposing exception text or paths."""
    for value in (getattr(error, "winerror", None), error.errno):
        if isinstance(value, int):
            if code := WINDOWS_LAUNCH_ERROR_CODES.get(value & 0xFFFF):
                return code
    return "PROCESS_LAUNCH_FAILED"


def build_launch_spec(
    copied_exe: Path,
    target: Path | None,
    data_root: Path,
    config_root: Path,
    workspace_root: Path,
    stderr_path: Path,
    base_env: dict[str, str] | None = None,
    ephemeral_openai_api_key: str | None = None,
) -> LaunchSpec:
    paths = [copied_exe, data_root, config_root, workspace_root, stderr_path]
    if target is not None:
        paths.append(target)
    if any(not path.is_absolute() for path in paths):
        raise ValueError("launch paths must be absolute")
    env = dict(os.environ if base_env is None else base_env)
    for secret in ("ANTHROPIC_API_KEY", "OPENAI_API_KEY", "MARKTURBO_TRANSLATE_MODEL"):
        env.pop(secret, None)
    env.update(
        {
            "MARKTURBO_DATA_DIR": str(data_root),
            "MARKTURBO_CONFIG_DIR": str(config_root),
            "RUST_LOG": "debug",
        }
    )
    if ephemeral_openai_api_key is not None:
        if not ephemeral_openai_api_key:
            raise ValueError("ephemeral OpenAI API key must not be empty")
        env["OPENAI_API_KEY"] = ephemeral_openai_api_key
    return LaunchSpec(
        args=(str(copied_exe),) if target is None else (str(copied_exe), str(target)),
        cwd=str(workspace_root),
        env=env,
        stderr_path=stderr_path,
    )


def has_unicode_clipboard_text(formats: set[int]) -> bool:
    return CF_UNICODETEXT in formats


def load_pywinauto() -> Any:
    try:
        from pywinauto import Application
        from pywinauto.controls.uiawrapper import UIAWrapper
        from pywinauto.uia_defines import IUIA, NoPatternInterfaceError
        from pywinauto.uia_element_info import UIAElementInfo
    except (ImportError, OSError) as error:
        raise HarnessBlocked(
            "PYWINAUTO_UNAVAILABLE", f"pywinauto import failed ({safe_exception_name(error)})"
        ) from None
    return Application, UIAElementInfo, UIAWrapper, IUIA, NoPatternInterfaceError


class OwnedProcess:
    """One suspended launch and its non-breakaway descendants, never a PID tree scan."""

    def __init__(self, win32: Win32, spec: LaunchSpec) -> None:
        self.win32 = win32
        self.spec = spec
        self.pid = 0
        self.returncode: int | None = None
        self._job = self._port = self._process = self._thread = None
        self._assigned = False
        self._closed = False
        self._cleanup_failure: HarnessFailure | None = None

    def start(self) -> None:
        kernel = self.win32.kernel32
        try:
            self._job = kernel.CreateJobObjectW(None, None)
            if not self._job:
                raise HarnessFailure("PROCESS_JOB_CREATE_FAILED")
            limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION()
            # Neither BREAKAWAY_OK nor SILENT_BREAKAWAY_OK is enabled.
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if not kernel.SetInformationJobObject(
                self._job, 9, ctypes.byref(limits), ctypes.sizeof(limits)
            ):
                raise HarnessFailure("PROCESS_JOB_LIMIT_FAILED")
            self._port = kernel.CreateIoCompletionPort(wt.HANDLE(-1), None, 0, 1)
            if not self._port:
                raise HarnessFailure("PROCESS_JOB_PORT_CREATE_FAILED")
            association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT(
                JOB_OBJECT_COMPLETION_KEY, self._port
            )
            if not kernel.SetInformationJobObject(
                self._job, 7, ctypes.byref(association), ctypes.sizeof(association)
            ):
                raise HarnessFailure("PROCESS_JOB_PORT_ASSOCIATE_FAILED")
            self._process, self._thread, self.pid = self.win32.create_suspended_process(
                self.spec
            )
            if not kernel.AssignProcessToJobObject(self._job, self._process):
                raise HarnessFailure("PROCESS_JOB_ASSIGN_FAILED")
            self._assigned = True
            if kernel.ResumeThread(self._thread) == 0xFFFFFFFF:
                raise HarnessFailure("PROCESS_RESUME_FAILED")
            if not kernel.CloseHandle(self._thread):
                raise HarnessFailure("PROCESS_HANDLE_CLOSE_FAILED")
            self._thread = None
        except BaseException:
            self.cleanup()
            raise

    def active_process_ids(self) -> tuple[int, ...]:
        if self._closed or not self._job:
            raise HarnessFailure("PROCESS_JOB_UNAVAILABLE")
        capacity = 16
        while True:
            buffer_size = (
                ctypes.sizeof(wt.DWORD) * 2 + ctypes.sizeof(ctypes.c_size_t) * capacity
            )
            buffer = ctypes.create_string_buffer(buffer_size)
            returned = wt.DWORD()
            succeeded = self.win32.kernel32.QueryInformationJobObject(
                self._job,
                JOB_OBJECT_BASIC_PROCESS_ID_LIST,
                buffer,
                buffer_size,
                ctypes.byref(returned),
            )
            info = ctypes.cast(
                buffer, ctypes.POINTER(JOBOBJECT_BASIC_PROCESS_ID_LIST)
            ).contents
            assigned = int(info.NumberOfAssignedProcesses)
            count = int(info.NumberOfProcessIdsInList)
            if succeeded:
                if assigned > capacity or count > capacity:
                    capacity = max(capacity * 2, assigned, count)
                    continue
                if count == 0:
                    raise HarnessFailure("PROCESS_JOB_EMPTY")
                process_ids = (ctypes.c_size_t * count).from_buffer(
                    buffer, ctypes.sizeof(wt.DWORD) * 2
                )
                return tuple(int(process_ids[index]) for index in range(count))
            if ctypes.get_last_error() != ERROR_MORE_DATA:
                raise HarnessFailure("PROCESS_JOB_QUERY_FAILED")
            capacity = max(capacity * 2, assigned, count)

    def poll(self) -> int | None:
        try:
            return self.wait(0)
        except subprocess.TimeoutExpired:
            return None

    def wait(self, timeout: float) -> int:
        if self.returncode is None:
            if self._cleanup_failure is not None:
                raise self._cleanup_failure
            result = self.win32.kernel32.WaitForSingleObject(
                self._process, math.ceil(timeout * 1000)
            )
            if result == WAIT_TIMEOUT:
                raise subprocess.TimeoutExpired(self.spec.args, timeout)
            if result != 0:
                raise HarnessFailure("PROCESS_WAIT_FAILED")
            code = wt.DWORD()
            if not self.win32.kernel32.GetExitCodeProcess(self._process, ctypes.byref(code)):
                raise HarnessFailure("PROCESS_EXIT_CODE_FAILED")
            self.returncode = int(code.value)
        return self.returncode

    def _wait_for_empty_job(self) -> None:
        # A job handle is NOT signaled on ordinary last-process exit. Subscribe
        # before assignment, then consume the private port's active-zero message.
        # Job notifications are not guaranteed delivery: absence is a failure,
        # never permission to scan/remove artifacts or infer quiescence from a PID.
        deadline = time.monotonic() + PROCESS_CLEANUP_TIMEOUT
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise HarnessFailure("PROCESS_JOB_QUIESCENCE_TIMEOUT")
            message = wt.DWORD()
            key = ctypes.c_size_t()
            overlapped = wt.LPVOID()
            if not self.win32.kernel32.GetQueuedCompletionStatus(
                self._port, ctypes.byref(message), ctypes.byref(key),
                ctypes.byref(overlapped), math.ceil(remaining * 1000),
            ):
                code = (
                    "PROCESS_JOB_QUIESCENCE_TIMEOUT"
                    if ctypes.get_last_error() == WAIT_TIMEOUT
                    else "PROCESS_JOB_QUIESCENCE_WAIT_FAILED"
                )
                raise HarnessFailure(code)
            if (
                key.value == JOB_OBJECT_COMPLETION_KEY
                and message.value == JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO
            ):
                return

    def cleanup(self) -> None:
        if not self._closed:
            kernel = self.win32.kernel32
            try:
                if self._assigned:
                    # Stop only this launch's job, even if its parent already exited.
                    if not kernel.TerminateJobObject(self._job, 1):
                        raise HarnessFailure("PROCESS_JOB_TERMINATE_FAILED")
                    self._wait_for_empty_job()
                elif self._process:
                    # Assignment failed: the unowned primary thread is still suspended.
                    if not kernel.TerminateProcess(self._process, 1):
                        raise HarnessFailure("CLEANUP_REAP_FAILED")
                if self._process:
                    self.wait(PROCESS_CLEANUP_TIMEOUT)
            except HarnessFailure as error:
                self._cleanup_failure = error
            except (OSError, subprocess.TimeoutExpired) as error:
                self._cleanup_failure = HarnessFailure(
                    "CLEANUP_REAP_FAILED", safe_exception_name(error)
                )
            except BaseException as error:
                self._cleanup_failure = HarnessFailure(
                    "CLEANUP_REAP_FAILED", safe_exception_name(error)
                )
                raise
            finally:
                # Closing the job is a kill-on-close backstop, not proof of exit.
                for name in ("_job", "_thread", "_process", "_port"):
                    handle = getattr(self, name)
                    if handle and not kernel.CloseHandle(handle):
                        self._cleanup_failure = self._cleanup_failure or HarnessFailure(
                            "PROCESS_HANDLE_CLOSE_FAILED"
                        )
                    setattr(self, name, None)
                self._closed = True
        if self._cleanup_failure is not None:
            raise self._cleanup_failure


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


class Win32:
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
        self.kernel32.CreateJobObjectW.argtypes = [wt.LPVOID, wt.LPCWSTR]
        self.kernel32.CreateJobObjectW.restype = wt.HANDLE
        self.kernel32.SetInformationJobObject.argtypes = [wt.HANDLE, ctypes.c_int, wt.LPVOID, wt.DWORD]
        self.kernel32.SetInformationJobObject.restype = wt.BOOL
        self.kernel32.QueryInformationJobObject.argtypes = [
            wt.HANDLE,
            ctypes.c_int,
            wt.LPVOID,
            wt.DWORD,
            ctypes.POINTER(wt.DWORD),
        ]
        self.kernel32.QueryInformationJobObject.restype = wt.BOOL
        self.kernel32.AssignProcessToJobObject.argtypes = [wt.HANDLE, wt.HANDLE]
        self.kernel32.AssignProcessToJobObject.restype = wt.BOOL
        self.kernel32.TerminateJobObject.argtypes = [wt.HANDLE, wt.UINT]
        self.kernel32.TerminateJobObject.restype = wt.BOOL
        self.kernel32.CreateIoCompletionPort.argtypes = [wt.HANDLE, wt.HANDLE, ctypes.c_size_t, wt.DWORD]
        self.kernel32.CreateIoCompletionPort.restype = wt.HANDLE
        self.kernel32.GetQueuedCompletionStatus.argtypes = [
            wt.HANDLE, ctypes.POINTER(wt.DWORD), ctypes.POINTER(ctypes.c_size_t),
            ctypes.POINTER(wt.LPVOID), wt.DWORD,
        ]
        self.kernel32.GetQueuedCompletionStatus.restype = wt.BOOL
        self.kernel32.ResumeThread.argtypes = [wt.HANDLE]
        self.kernel32.ResumeThread.restype = wt.DWORD
        self.kernel32.WaitForSingleObject.argtypes = [wt.HANDLE, wt.DWORD]
        self.kernel32.WaitForSingleObject.restype = wt.DWORD
        self.kernel32.GetExitCodeProcess.argtypes = [wt.HANDLE, ctypes.POINTER(wt.DWORD)]
        self.kernel32.GetExitCodeProcess.restype = wt.BOOL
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

    def create_suspended_process(self, spec: LaunchSpec) -> tuple[int, int, int]:
        # CPython's Windows primitive retains the primary thread handle (Popen
        # closes it). Its STARTUPINFO handle_list avoids leaking other handles.
        import _winapi
        import msvcrt

        handles: list[int] = []
        try:
            with open(os.devnull, "r+b") as null, spec.stderr_path.open("ab") as stderr:
                current = _winapi.GetCurrentProcess()
                for stream in (null, stderr):
                    handles.append(_winapi.DuplicateHandle(
                        current, msvcrt.get_osfhandle(stream.fileno()), current,
                        0, True, _winapi.DUPLICATE_SAME_ACCESS,
                    ))
                startup = subprocess.STARTUPINFO()
                startup.dwFlags = subprocess.STARTF_USESTDHANDLES
                startup.hStdInput = startup.hStdOutput = handles[0]
                startup.hStdError = handles[1]
                startup.lpAttributeList = {"handle_list": handles}
                process, thread, pid, _tid = _winapi.CreateProcess(
                    spec.args[0], subprocess.list2cmdline(spec.args), None, None,
                    True, CREATE_SUSPENDED, spec.env, spec.cwd, startup,
                )
                return process, thread, pid
        finally:
            for handle in handles:
                _winapi.CloseHandle(handle)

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
        show_window = self._restore_if_minimized(hwnd)
        bring_to_top = bool(self.user32.BringWindowToTop(hwnd))
        set_foreground = bool(self.user32.SetForegroundWindow(hwnd))
        foreground = int(self.user32.GetForegroundWindow() or 0)
        if foreground == hwnd:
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

        nsh 0.8.0 gives the IFileSaveDialog an owner of the hidden surface
        window, not the visible main window, so a picker is found by its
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


CLIPBOARD_OPEN_TIMEOUT_SECONDS = 3.0
CLIPBOARD_OPEN_RETRY_SECONDS = 0.02
CLIPBOARD_SETTLE_SECONDS = 0.15
CLIPBOARD_SETTLE_TIMEOUT_SECONDS = 2.0
CLIPBOARD_SETTLE_POLL_SECONDS = 0.02
CLIPBOARD_VERIFY_ATTEMPTS = 4
CLIPBOARD_VERIFY_TIMEOUT_SECONDS = 5.0


def open_clipboard_with_retry(
    open_clipboard: Callable[[], bool],
    owner_window_present: Callable[[], bool],
    timeout: float = CLIPBOARD_OPEN_TIMEOUT_SECONDS,
    *,
    clock: Callable[[], float] = time.perf_counter,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    """Open the clipboard, retrying while another process holds it; the attempt count.

    Windows lets one process open the clipboard at a time, and clipboard
    listeners (the RDP clipboard redirector, clipboard managers) open it
    briefly after every change: a single failed attempt is contention, not
    an unavailable clipboard. A clipboard still held at the deadline blocks
    the run with content-free diagnostics: the attempt count and whether a
    window (the holder) has it open."""
    deadline = clock() + timeout
    attempts = 0
    while True:
        attempts += 1
        if open_clipboard():
            return attempts
        if clock() >= deadline:
            raise HarnessBlocked(
                "CLIPBOARD_UNAVAILABLE",
                diagnostics={
                    "clipboard_open_attempts": attempts,
                    "clipboard_owner_window_present": owner_window_present(),
                },
            )
        sleep(CLIPBOARD_OPEN_RETRY_SECONDS)


def _wait_clipboard_settled(
    sequence: Callable[[], int],
    clock: Callable[[], float],
    sleep: Callable[[float], None],
    deadline: float,
) -> int | None:
    """The change count once it holds still before `deadline`; None if it does not."""
    if clock() >= deadline:
        return None
    last = sequence()
    stable_since = clock()
    while clock() < deadline:
        sleep(CLIPBOARD_SETTLE_POLL_SECONDS)
        now = clock()
        current = sequence()
        if current != last:
            last = current
            stable_since = now
        elif now - stable_since >= CLIPBOARD_SETTLE_SECONDS:
            return last
    return None


class _ClipboardApi:
    """The Win32 text clipboard, declared once."""

    _instance: _ClipboardApi | None = None

    def __init__(self) -> None:
        user32 = ctypes.WinDLL("user32", use_last_error=True)
        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        user32.OpenClipboard.argtypes = [wt.HWND]
        user32.OpenClipboard.restype = wt.BOOL
        user32.CloseClipboard.restype = wt.BOOL
        user32.GetOpenClipboardWindow.restype = wt.HWND
        user32.EnumClipboardFormats.argtypes = [wt.UINT]
        user32.EnumClipboardFormats.restype = wt.UINT
        user32.IsClipboardFormatAvailable.argtypes = [wt.UINT]
        user32.IsClipboardFormatAvailable.restype = wt.BOOL
        user32.GetClipboardData.argtypes = [wt.UINT]
        user32.GetClipboardData.restype = wt.HANDLE
        user32.EmptyClipboard.restype = wt.BOOL
        user32.SetClipboardData.argtypes = [wt.UINT, wt.HANDLE]
        user32.SetClipboardData.restype = wt.HANDLE
        kernel32.GlobalAlloc.argtypes = [wt.UINT, ctypes.c_size_t]
        kernel32.GlobalAlloc.restype = wt.HGLOBAL
        kernel32.GlobalFree.argtypes = [wt.HGLOBAL]
        kernel32.GlobalFree.restype = wt.HGLOBAL
        kernel32.GlobalLock.argtypes = [wt.HGLOBAL]
        kernel32.GlobalLock.restype = wt.LPVOID
        kernel32.GlobalUnlock.argtypes = [wt.HGLOBAL]
        kernel32.GlobalUnlock.restype = wt.BOOL
        user32.GetClipboardSequenceNumber.restype = wt.DWORD
        self.user32 = user32
        self.kernel32 = kernel32

    @classmethod
    def get(cls) -> _ClipboardApi:
        if cls._instance is None:
            cls._instance = cls()
        return cls._instance

    def open(self, timeout: float | None = None) -> None:
        open_clipboard_with_retry(
            lambda: bool(self.user32.OpenClipboard(None)),
            lambda: bool(self.user32.GetOpenClipboardWindow()),
            CLIPBOARD_OPEN_TIMEOUT_SECONDS if timeout is None else timeout,
        )


def clipboard_sequence_number() -> int:
    """The clipboard's change count (`GetClipboardSequenceNumber`)."""
    return int(_ClipboardApi.get().user32.GetClipboardSequenceNumber())


def write_clipboard_text_verified(
    value: str | None,
    write: Callable[[str | None, float], None],
    read: Callable[[float], str | None],
    sequence: Callable[[], int],
    *,
    clock: Callable[[], float] = time.perf_counter,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    """Write `value` and read it back until it holds; the number of rewrites.

    One deadline bounds the whole verify: every write, settle and read-back
    consumes its remaining time, and a matching read that lands at or past the
    deadline is not a success. An unsettled change count is a failed attempt,
    never the value a relay happened to expose mid-round, and a read-back that
    transiently fails with `CLIPBOARD_TEXT_READ_FAILED` is one too; any other
    blocked code propagates. A value still unread after the attempt and time
    budgets blocks the run with the content-free `CLIPBOARD_TEXT_READ_FAILED`.
    """
    deadline = clock() + CLIPBOARD_VERIFY_TIMEOUT_SECONDS
    for attempt in range(CLIPBOARD_VERIFY_ATTEMPTS):
        if attempt:
            count("clipboard_retries")
        remaining = deadline - clock()
        if remaining <= 0.0:
            break
        write(value, remaining)
        settled = _wait_clipboard_settled(
            sequence, clock, sleep, min(deadline, clock() + CLIPBOARD_SETTLE_TIMEOUT_SECONDS)
        )
        if settled is None:
            continue
        remaining = deadline - clock()
        if remaining <= 0.0:
            break
        try:
            observed = read(remaining)
        except HarnessBlocked as error:
            if error.code != "CLIPBOARD_TEXT_READ_FAILED":
                raise
            continue
        if observed == value:
            if clock() >= deadline or sequence() != settled:
                continue
            return attempt
        if clock() >= deadline:
            break
    raise HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")


class ClipboardSnapshotUnknown:
    """A snapshot whose change count never settled: its text is unknown, not
    empty."""


CLIPBOARD_SNAPSHOT_UNKNOWN = ClipboardSnapshotUnknown()


def read_clipboard_text_settled(
    read: Callable[[float], str | None],
    *,
    sequence: Callable[[], int] = clipboard_sequence_number,
    clock: Callable[[], float] = time.perf_counter,
    sleep: Callable[[float], None] = time.sleep,
) -> str | None | ClipboardSnapshotUnknown:
    """The clipboard's text once its change count settles; None for no text.

    The session's start-of-run save reads through this: a relay mid-round can
    show an empty clipboard, so an empty read is retried the same way, and a
    clipboard that truly holds no text is not an error. An unsettled change
    count is a failed attempt that reads nothing, so the snapshot never keeps
    the relay's intermediate text, and neither does a change count that moves
    across the read. A read that transiently fails with
    `CLIPBOARD_TEXT_READ_FAILED` is also a failed attempt that reads nothing;
    any other blocked code propagates. None answers only when a settled,
    still-settled read landed before the deadline and found no text, and any
    other end of the loop is `CLIPBOARD_SNAPSHOT_UNKNOWN`, never an empty
    clipboard.
    """
    deadline = clock() + CLIPBOARD_VERIFY_TIMEOUT_SECONDS
    snapshot: str | None | ClipboardSnapshotUnknown = CLIPBOARD_SNAPSHOT_UNKNOWN
    for _ in range(CLIPBOARD_VERIFY_ATTEMPTS):
        snapshot = CLIPBOARD_SNAPSHOT_UNKNOWN
        settled = _wait_clipboard_settled(
            sequence, clock, sleep, min(deadline, clock() + CLIPBOARD_SETTLE_TIMEOUT_SECONDS)
        )
        if settled is None:
            continue
        remaining = deadline - clock()
        if remaining <= 0.0:
            break
        try:
            snapshot = read(remaining)
        except HarnessBlocked as error:
            if error.code != "CLIPBOARD_TEXT_READ_FAILED":
                raise
            continue
        if clock() >= deadline or sequence() != settled:
            snapshot = CLIPBOARD_SNAPSHOT_UNKNOWN
        elif snapshot is not None:
            return snapshot
    return snapshot


_CLIPBOARD_SENTINEL_COUNTER = itertools.count(1)


def clipboard_sentinel() -> str:
    """A unique value an editor read puts on the clipboard before copying.

    The read accepts only text that differs from this sentinel, so a copy
    that never landed leaves a value it rejects; the Remote Desktop
    clipboard relay can move the change count without the app copying.
    """
    return f"markturbo-harness-clipboard-{os.getpid()}-{next(_CLIPBOARD_SENTINEL_COUNTER)}"


def read_clipboard_text(timeout: float | None = None) -> str | None:
    """The clipboard's Unicode text, None when it holds none.

    A clipboard with other formats but no text blocks the run: the harness
    could neither use nor restore it faithfully. `timeout` bounds the open
    retries when a caller shares one verify deadline."""
    api = _ClipboardApi.get()
    user32, kernel32 = api.user32, api.kernel32
    api.open(timeout)
    try:
        formats: set[int] = set()
        format_id = 0
        while format_id := int(user32.EnumClipboardFormats(format_id)):
            formats.add(format_id)
        if formats and not has_unicode_clipboard_text(formats):
            raise HarnessBlocked("CLIPBOARD_CONTAINS_NON_TEXT")
        if not user32.IsClipboardFormatAvailable(CF_UNICODETEXT):
            return None
        handle = user32.GetClipboardData(CF_UNICODETEXT)
        if not handle:
            raise HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")
        pointer = kernel32.GlobalLock(handle)
        if not pointer:
            raise HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")
        try:
            return ctypes.wstring_at(pointer)
        finally:
            kernel32.GlobalUnlock(handle)
    finally:
        user32.CloseClipboard()


def write_clipboard_text(value: str | None, timeout: float | None = None) -> None:
    """Replace the clipboard with `value`, or empty it for None.

    `timeout` bounds the open retries when a caller shares one deadline."""
    api = _ClipboardApi.get()
    user32, kernel32 = api.user32, api.kernel32
    api.open(timeout)
    try:
        if not user32.EmptyClipboard():
            raise HarnessBlocked("CLIPBOARD_WRITE_FAILED")
        if value is None:
            return
        payload = value.encode("utf-16-le") + b"\0\0"
        handle = kernel32.GlobalAlloc(GMEM_MOVEABLE, len(payload))
        if not handle:
            raise HarnessBlocked("CLIPBOARD_WRITE_FAILED")
        pointer = kernel32.GlobalLock(handle)
        if not pointer:
            kernel32.GlobalFree(handle)
            raise HarnessBlocked("CLIPBOARD_WRITE_FAILED")
        ctypes.memmove(pointer, payload, len(payload))
        kernel32.GlobalUnlock(handle)
        if not user32.SetClipboardData(CF_UNICODETEXT, handle):
            kernel32.GlobalFree(handle)
            raise HarnessBlocked("CLIPBOARD_WRITE_FAILED")
    finally:
        user32.CloseClipboard()


def key_input(key: int, key_up: bool) -> INPUT:
    flags = KEYEVENTF_KEYUP if key_up else 0
    return INPUT(type=INPUT_KEYBOARD, ki=KEYBDINPUT(key, 0, flags, 0, 0))


def mouse_input(flags: int) -> INPUT:
    return INPUT(type=INPUT_MOUSE, mi=MOUSEINPUT(0, 0, 0, flags, 0, 0))


def unicode_input(unit: int, key_up: bool) -> INPUT:
    flags = KEYEVENTF_UNICODE | (KEYEVENTF_KEYUP if key_up else 0)
    return INPUT(type=INPUT_KEYBOARD, ki=KEYBDINPUT(0, unit, flags, 0, 0))


def remove_tree_with_retry(root: Path, timeout: float = ISOLATION_CLEANUP_TIMEOUT) -> None:
    deadline = time.perf_counter() + timeout
    while True:
        try:
            shutil.rmtree(root)
            return
        except FileNotFoundError:
            return
        except PermissionError:
            if time.perf_counter() >= deadline:
                raise
            time.sleep(ISOLATION_CLEANUP_RETRY_INTERVAL)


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
