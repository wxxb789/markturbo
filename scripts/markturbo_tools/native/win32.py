"""Win32 native-acceptance interface and verified Unicode clipboard operations."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import itertools
import os
import time
from collections.abc import Callable
from typing import Any

from .runtime import HarnessBlocked, count, safe_exception_name
from .win32_desktop import (
    DESKTOP_READOBJECTS,
    DESKTOP_SWITCHDESKTOP,
    ES_CONTINUOUS,
    ES_DISPLAY_REQUIRED,
    ES_SYSTEM_REQUIRED,
    FOCUS_SETTLE_FRAMES,
    FOREGROUND_RECOVERY_PROMPT,
    FOREGROUND_RECOVERY_SECONDS,
    FOREGROUND_TIMEOUT_SECONDS,
    GUITHREADINFO,
    GW_OWNER,
    HARDWAREINPUT,
    INPUT,
    INPUT_KEYBOARD,
    INPUT_MOUSE,
    INPUT_UNION,
    integrity_name,
    key_input,
    KEYBDINPUT,
    KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE,
    MARKTURBO_PROCESS_IMAGE,
    mouse_input,
    MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP,
    MOUSEINPUT,
    NSH_WINDOW_CLASS,
    PROCESS_IMAGE_CAPACITY,
    process_image_category,
    PROCESS_IMAGE_FACT_CATEGORIES,
    PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE,
    SID_AND_ATTRIBUTES,
    SW_RESTORE,
    TASK_DIALOG_BUTTON_CLASS,
    TASK_DIALOG_CLASS,
    TOKEN_INTEGRITY_LEVEL,
    TOKEN_MANDATORY_LABEL_STRUCT,
    TOKEN_QUERY,
    unicode_input,
    UOI_NAME,
    VK_A,
    VK_B,
    VK_BACK,
    VK_C,
    VK_CONTROL,
    VK_ESCAPE,
    VK_MENU,
    VK_RETURN,
    VK_S,
    VK_W,
    VK_Z,
    WEBVIEW2_POPUP_CLASS,
    WEBVIEW2_POPUP_PROCESS_IMAGE,
    Win32,
    WINDOW_CLASS_CAPACITY,
    WINDOW_FACT_CATEGORIES,
    window_fact_category,
    WM_CLOSE,
    WTS_ACTIVE,
    WTS_CONNECT_STATE,
)
from .win32_job import (
    build_launch_spec,
    CREATE_SUSPENDED,
    ERROR_MORE_DATA,
    IO_COUNTERS,
    ISOLATION_CLEANUP_RETRY_INTERVAL,
    ISOLATION_CLEANUP_TIMEOUT,
    JOB_OBJECT_BASIC_PROCESS_ID_LIST,
    JOB_OBJECT_COMPLETION_KEY,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO,
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT,
    JOBOBJECT_BASIC_LIMIT_INFORMATION,
    JOBOBJECT_BASIC_PROCESS_ID_LIST,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    launch_failure_code,
    LaunchSpec,
    OwnedProcess,
    PROCESS_CLEANUP_TIMEOUT,
    remove_tree_with_retry,
    WAIT_TIMEOUT,
    WINDOWS_LAUNCH_ERROR_CODES,
)


CF_UNICODETEXT = 13
GMEM_MOVEABLE = 0x0002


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


__all__ = [
    "build_launch_spec",
    "CF_UNICODETEXT",
    "CLIPBOARD_OPEN_RETRY_SECONDS",
    "CLIPBOARD_OPEN_TIMEOUT_SECONDS",
    "clipboard_sentinel",
    "clipboard_sequence_number",
    "CLIPBOARD_SETTLE_POLL_SECONDS",
    "CLIPBOARD_SETTLE_SECONDS",
    "CLIPBOARD_SETTLE_TIMEOUT_SECONDS",
    "CLIPBOARD_SNAPSHOT_UNKNOWN",
    "CLIPBOARD_VERIFY_ATTEMPTS",
    "CLIPBOARD_VERIFY_TIMEOUT_SECONDS",
    "ClipboardSnapshotUnknown",
    "CREATE_SUSPENDED",
    "DESKTOP_READOBJECTS",
    "DESKTOP_SWITCHDESKTOP",
    "ERROR_MORE_DATA",
    "ES_CONTINUOUS",
    "ES_DISPLAY_REQUIRED",
    "ES_SYSTEM_REQUIRED",
    "FOCUS_SETTLE_FRAMES",
    "FOREGROUND_RECOVERY_PROMPT",
    "FOREGROUND_RECOVERY_SECONDS",
    "FOREGROUND_TIMEOUT_SECONDS",
    "GMEM_MOVEABLE",
    "GUITHREADINFO",
    "GW_OWNER",
    "HARDWAREINPUT",
    "has_unicode_clipboard_text",
    "INPUT",
    "INPUT_KEYBOARD",
    "INPUT_MOUSE",
    "INPUT_UNION",
    "integrity_name",
    "IO_COUNTERS",
    "ISOLATION_CLEANUP_RETRY_INTERVAL",
    "ISOLATION_CLEANUP_TIMEOUT",
    "JOB_OBJECT_BASIC_PROCESS_ID_LIST",
    "JOB_OBJECT_COMPLETION_KEY",
    "JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE",
    "JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO",
    "JOBOBJECT_ASSOCIATE_COMPLETION_PORT",
    "JOBOBJECT_BASIC_LIMIT_INFORMATION",
    "JOBOBJECT_BASIC_PROCESS_ID_LIST",
    "JOBOBJECT_EXTENDED_LIMIT_INFORMATION",
    "key_input",
    "KEYBDINPUT",
    "KEYEVENTF_KEYUP",
    "KEYEVENTF_UNICODE",
    "launch_failure_code",
    "LaunchSpec",
    "load_pywinauto",
    "MARKTURBO_PROCESS_IMAGE",
    "mouse_input",
    "MOUSEEVENTF_LEFTDOWN",
    "MOUSEEVENTF_LEFTUP",
    "MOUSEINPUT",
    "NSH_WINDOW_CLASS",
    "open_clipboard_with_retry",
    "OwnedProcess",
    "PROCESS_CLEANUP_TIMEOUT",
    "PROCESS_IMAGE_CAPACITY",
    "process_image_category",
    "PROCESS_IMAGE_FACT_CATEGORIES",
    "PROCESS_QUERY_LIMITED_INFORMATION",
    "PROCESS_TERMINATE",
    "read_clipboard_text",
    "read_clipboard_text_settled",
    "remove_tree_with_retry",
    "SID_AND_ATTRIBUTES",
    "SW_RESTORE",
    "TASK_DIALOG_BUTTON_CLASS",
    "TASK_DIALOG_CLASS",
    "TOKEN_INTEGRITY_LEVEL",
    "TOKEN_MANDATORY_LABEL_STRUCT",
    "TOKEN_QUERY",
    "unicode_input",
    "UOI_NAME",
    "VK_A",
    "VK_B",
    "VK_BACK",
    "VK_C",
    "VK_CONTROL",
    "VK_ESCAPE",
    "VK_MENU",
    "VK_RETURN",
    "VK_S",
    "VK_W",
    "VK_Z",
    "WAIT_TIMEOUT",
    "WEBVIEW2_POPUP_CLASS",
    "WEBVIEW2_POPUP_PROCESS_IMAGE",
    "Win32",
    "WINDOW_CLASS_CAPACITY",
    "WINDOW_FACT_CATEGORIES",
    "window_fact_category",
    "WINDOWS_LAUNCH_ERROR_CODES",
    "WM_CLOSE",
    "write_clipboard_text",
    "write_clipboard_text_verified",
    "WTS_ACTIVE",
    "WTS_CONNECT_STATE",
]
