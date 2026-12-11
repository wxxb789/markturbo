"""Win32 process counters, window enumeration, and geometry helpers."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import subprocess
import sys
import time
from dataclasses import dataclass
from pathlib import Path


MAIN_WINDOW_TITLE = "MarkTurbo"
WM_CLOSE = 0x0010
SW_RESTORE = 9
SWP_NOZORDER = 0x0004
SWP_NOACTIVATE = 0x0010
VK_F24 = 0x87
PDH_FMT_DOUBLE = 0x00000200
PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010
MB = 1024 * 1024

if sys.platform == "win32":
    psapi = ctypes.WinDLL("psapi", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    pdh = ctypes.WinDLL("pdh", use_last_error=True)
else:
    # Keep geometry and parsing helpers importable for cross-platform tests.
    psapi = kernel32 = user32 = pdh = None


class PROCESS_MEMORY_COUNTERS(ctypes.Structure):
    _fields_ = [
        ("cb", wt.DWORD),
        ("PageFaultCount", wt.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


class FILETIME(ctypes.Structure):
    _fields_ = [("dwLowDateTime", wt.DWORD), ("dwHighDateTime", wt.DWORD)]


class PDH_FMT_COUNTERVALUE_UNION(ctypes.Union):
    _fields_ = [("longValue", ctypes.c_long), ("doubleValue", ctypes.c_double)]


class PDH_FMT_COUNTERVALUE(ctypes.Structure):
    _anonymous_ = ("value",)
    _fields_ = [("CStatus", wt.DWORD), ("value", PDH_FMT_COUNTERVALUE_UNION)]


class RECT(ctypes.Structure):
    _fields_ = [
        ("left", ctypes.c_long),
        ("top", ctypes.c_long),
        ("right", ctypes.c_long),
        ("bottom", ctypes.c_long),
    ]


class POINT(ctypes.Structure):
    _fields_ = [("x", ctypes.c_long), ("y", ctypes.c_long)]


@dataclass(frozen=True)
class ProcessMemory:
    working_set_mb: float
    private_mb: float
    peak_working_set_mb: float
    page_faults: int


if sys.platform == "win32":
    user32.GetClientRect.argtypes = [wt.HWND, ctypes.POINTER(RECT)]
    user32.GetClientRect.restype = wt.BOOL
    user32.ClientToScreen.argtypes = [wt.HWND, ctypes.POINTER(POINT)]
    user32.ClientToScreen.restype = wt.BOOL
    user32.SetWindowPos.argtypes = [
        wt.HWND,
        wt.HWND,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        wt.UINT,
    ]
    user32.SetWindowPos.restype = wt.BOOL
    kernel32.GetSystemTimes.argtypes = [
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
        ctypes.POINTER(FILETIME),
    ]
    kernel32.GetSystemTimes.restype = wt.BOOL
    kernel32.QueryPerformanceCounter.argtypes = [ctypes.POINTER(ctypes.c_longlong)]
    kernel32.QueryPerformanceCounter.restype = wt.BOOL
    kernel32.QueryPerformanceFrequency.argtypes = [ctypes.POINTER(ctypes.c_longlong)]
    kernel32.QueryPerformanceFrequency.restype = wt.BOOL
    pdh.PdhOpenQueryW.argtypes = [wt.LPCWSTR, ctypes.c_size_t, ctypes.POINTER(wt.HANDLE)]
    pdh.PdhOpenQueryW.restype = ctypes.c_long
    pdh.PdhAddEnglishCounterW.argtypes = [
        wt.HANDLE,
        wt.LPCWSTR,
        ctypes.c_size_t,
        ctypes.POINTER(wt.HANDLE),
    ]
    pdh.PdhAddEnglishCounterW.restype = ctypes.c_long
    pdh.PdhCollectQueryData.argtypes = [wt.HANDLE]
    pdh.PdhCollectQueryData.restype = ctypes.c_long
    pdh.PdhGetFormattedCounterValue.argtypes = [
        wt.HANDLE,
        wt.DWORD,
        ctypes.POINTER(wt.DWORD),
        ctypes.POINTER(PDH_FMT_COUNTERVALUE),
    ]
    pdh.PdhGetFormattedCounterValue.restype = ctypes.c_long
    pdh.PdhCloseQuery.argtypes = [wt.HANDLE]
    pdh.PdhCloseQuery.restype = ctypes.c_long
    user32.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, wt.LPARAM]
    user32.PostMessageW.restype = wt.BOOL
    user32.ShowWindow.argtypes = [wt.HWND, ctypes.c_int]
    user32.ShowWindow.restype = wt.BOOL


def _open(pid: int) -> int:
    handle = kernel32.OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, pid)
    if not handle:
        raise OSError(ctypes.get_last_error(), f"OpenProcess({pid})")
    return handle


def process_memory(pid: int) -> ProcessMemory:
    """Working set, private bytes, peak working set and page faults."""
    handle = _open(pid)
    try:
        counters = PROCESS_MEMORY_COUNTERS()
        counters.cb = ctypes.sizeof(counters)
        if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            raise OSError(ctypes.get_last_error(), "GetProcessMemoryInfo")
        return ProcessMemory(
            counters.WorkingSetSize / MB,
            counters.PagefileUsage / MB,
            counters.PeakWorkingSetSize / MB,
            int(counters.PageFaultCount),
        )
    finally:
        kernel32.CloseHandle(handle)


def memory(pid: int) -> tuple[float, float, float]:
    """Working set, private bytes and peak working set, in MB."""
    sample = process_memory(pid)
    return sample.working_set_mb, sample.private_mb, sample.peak_working_set_mb


def performance_counter() -> int:
    value = ctypes.c_longlong()
    if not kernel32.QueryPerformanceCounter(ctypes.byref(value)):
        raise OSError(ctypes.get_last_error(), "QueryPerformanceCounter")
    return int(value.value)


def performance_frequency() -> int:
    value = ctypes.c_longlong()
    if not kernel32.QueryPerformanceFrequency(ctypes.byref(value)):
        raise OSError(ctypes.get_last_error(), "QueryPerformanceFrequency")
    return int(value.value)


def _filetime_ticks(value: FILETIME) -> int:
    return (value.dwHighDateTime << 32) | value.dwLowDateTime


def cpu_seconds(pid: int) -> float:
    """Total kernel + user CPU time consumed, in seconds."""
    handle = _open(pid)
    try:
        creation, exit_, kernel, user = FILETIME(), FILETIME(), FILETIME(), FILETIME()
        if not kernel32.GetProcessTimes(
            handle,
            ctypes.byref(creation),
            ctypes.byref(exit_),
            ctypes.byref(kernel),
            ctypes.byref(user),
        ):
            raise OSError(ctypes.get_last_error(), "GetProcessTimes")
        return (_filetime_ticks(kernel) + _filetime_ticks(user)) / 1e7
    finally:
        kernel32.CloseHandle(handle)


def system_cpu_times() -> tuple[int, int, int]:
    """System idle, kernel, and user time in 100ns ticks."""
    idle, kernel, user = FILETIME(), FILETIME(), FILETIME()
    if not kernel32.GetSystemTimes(
        ctypes.byref(idle), ctypes.byref(kernel), ctypes.byref(user)
    ):
        raise OSError(ctypes.get_last_error(), "GetSystemTimes")
    return _filetime_ticks(idle), _filetime_ticks(kernel), _filetime_ticks(user)


class DiskBusyCounter:
    """Low-overhead PDH reader for total physical-disk busy time."""

    def __init__(self) -> None:
        self.query = wt.HANDLE()
        self.counter = wt.HANDLE()
        status = pdh.PdhOpenQueryW(None, 0, ctypes.byref(self.query))
        if status:
            raise OSError(status, "PdhOpenQueryW")
        status = pdh.PdhAddEnglishCounterW(
            self.query,
            r"\PhysicalDisk(_Total)\% Disk Time",
            0,
            ctypes.byref(self.counter),
        )
        if status:
            pdh.PdhCloseQuery(self.query)
            raise OSError(status, "PdhAddEnglishCounterW")
        status = pdh.PdhCollectQueryData(self.query)
        if status:
            self.close()
            raise OSError(status, "PdhCollectQueryData")

    def sample(self) -> float:
        status = pdh.PdhCollectQueryData(self.query)
        if status:
            raise OSError(status, "PdhCollectQueryData")
        value = PDH_FMT_COUNTERVALUE()
        status = pdh.PdhGetFormattedCounterValue(
            self.counter, PDH_FMT_DOUBLE, None, ctypes.byref(value)
        )
        if status:
            raise OSError(status, "PdhGetFormattedCounterValue")
        return max(0.0, value.doubleValue)

    def close(self) -> None:
        if self.query:
            pdh.PdhCloseQuery(self.query)
            self.query = wt.HANDLE()

    def __enter__(self) -> "DiskBusyCounter":
        return self

    def __exit__(self, *_: object) -> None:
        self.close()


def thread_count(pid: int) -> int:
    """Threads in the process, via a toolhelp snapshot."""
    th32cs_snapthread = 0x00000004

    class THREADENTRY32(ctypes.Structure):
        _fields_ = [
            ("dwSize", wt.DWORD),
            ("cntUsage", wt.DWORD),
            ("th32ThreadID", wt.DWORD),
            ("th32OwnerProcessID", wt.DWORD),
            ("tpBasePri", ctypes.c_long),
            ("tpDeltaPri", ctypes.c_long),
            ("dwFlags", wt.DWORD),
        ]

    snap = kernel32.CreateToolhelp32Snapshot(th32cs_snapthread, 0)
    if snap == -1:
        return -1
    try:
        entry = THREADENTRY32()
        entry.dwSize = ctypes.sizeof(entry)
        count = 0
        ok = kernel32.Thread32First(snap, ctypes.byref(entry))
        while ok:
            if entry.th32OwnerProcessID == pid:
                count += 1
            ok = kernel32.Thread32Next(snap, ctypes.byref(entry))
        return count
    finally:
        kernel32.CloseHandle(snap)


def window_rect(hwnd: int) -> RECT:
    rect = RECT()
    user32.GetWindowRect(hwnd, ctypes.byref(rect))
    return rect


def client_rect(hwnd: int) -> RECT:
    """The client rectangle in screen coordinates."""
    rect = RECT()
    if not user32.GetClientRect(hwnd, ctypes.byref(rect)):
        raise OSError(ctypes.get_last_error(), "GetClientRect")
    top_left = POINT(rect.left, rect.top)
    bottom_right = POINT(rect.right, rect.bottom)
    if not user32.ClientToScreen(hwnd, ctypes.byref(top_left)):
        raise OSError(ctypes.get_last_error(), "ClientToScreen(top-left)")
    if not user32.ClientToScreen(hwnd, ctypes.byref(bottom_right)):
        raise OSError(ctypes.get_last_error(), "ClientToScreen(bottom-right)")
    return RECT(top_left.x, top_left.y, bottom_right.x, bottom_right.y)


def class_name(hwnd: int) -> str:
    buf = ctypes.create_unicode_buffer(256)
    user32.GetClassNameW(hwnd, buf, 256)
    return buf.value


def window_text(hwnd: int) -> str:
    length = user32.GetWindowTextLengthW(hwnd)
    buf = ctypes.create_unicode_buffer(length + 1)
    user32.GetWindowTextW(hwnd, buf, len(buf))
    return buf.value


def main_window(pid: int) -> int | None:
    """The process's titled main window, or None if it has none yet."""
    best: list[tuple[int, int]] = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def callback(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if (
            owner.value == pid
            and user32.IsWindowVisible(hwnd)
            and window_text(hwnd) == MAIN_WINDOW_TITLE
        ):
            rect = window_rect(hwnd)
            area = (rect.right - rect.left) * (rect.bottom - rect.top)
            if area > 0:
                best.append((area, hwnd))
        return True

    user32.EnumWindows(callback, 0)
    return max(best)[1] if best else None


def top_windows(pid: int) -> list[int]:
    """Every non-message top-level window owned by the process."""
    found: list[int] = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def callback(hwnd, _):
        owner = wt.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            found.append(hwnd)
        return True

    user32.EnumWindows(callback, 0)
    main = main_window(pid)

    def sort_key(hwnd: int) -> tuple[bool, int]:
        width, height = rect_size(window_rect(hwnd))
        return hwnd == main, max(width, 0) * max(height, 0)

    return sorted(found, key=sort_key, reverse=True)


def is_system_input_helper(hwnd: int) -> bool:
    """Whether Windows created a non-product IME helper for this process."""
    width, height = rect_size(window_rect(hwnd))
    return (
        class_name(hwnd) in {"IME", "MSCTFIME UI"}
        and not user32.IsWindowVisible(hwnd)
        and width == 0
        and height == 0
    )


def child_windows(hwnd: int) -> list[tuple[int, str, RECT, bool]]:
    """Every child window, with its class, screen rect and visibility."""
    out: list[tuple[int, str, RECT, bool]] = []

    @ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
    def callback(child, _):
        out.append(
            (child, class_name(child), window_rect(child), bool(user32.IsWindowVisible(child)))
        )
        return True

    user32.EnumChildWindows(hwnd, callback, 0)
    return out


def rect_size(rect: RECT) -> tuple[int, int]:
    return rect.right - rect.left, rect.bottom - rect.top


def rect_tuple(rect: RECT) -> tuple[int, int, int, int]:
    return rect.left, rect.top, rect.right, rect.bottom


def rect_contains(outer: RECT, inner: RECT) -> bool:
    return (
        inner.left >= outer.left
        and inner.top >= outer.top
        and inner.right <= outer.right
        and inner.bottom <= outer.bottom
    )


def usable_child_rects(
    children: list[tuple[int, str, RECT, bool]],
    expected_class: str,
    parent_client: RECT,
) -> list[tuple[int, int, int, int]]:
    """Visible, non-empty expected children fully inside the client area."""
    usable = []
    for _, cls, rect, visible in children:
        width, height = rect_size(rect)
        if (
            cls == expected_class
            and visible
            and width > 0
            and height > 0
            and rect_contains(parent_client, rect)
        ):
            usable.append(rect_tuple(rect))
    return sorted(usable)


def expected_child_failures(
    children: list[tuple[int, str, RECT, bool]],
    expected_classes: list[str],
    parent_client: RECT,
    require_native_chrome_insets: bool = False,
) -> list[str]:
    failures = []
    for expected in expected_classes:
        matching = [item for item in children if item[1] == expected]
        usable = usable_child_rects(children, expected, parent_client)
        if usable and require_native_chrome_insets:
            inset_children = [
                rect
                for rect in usable
                if rect[1] > parent_client.top and rect[3] < parent_client.bottom
            ]
            if not inset_children:
                observed = ", ".join(
                    f"top={top - parent_client.top},bottom={parent_client.bottom - bottom}"
                    for _, top, _, bottom in usable
                )
                failures.append(
                    f"child class {expected!r} leaves no positive top and bottom "
                    f"native-chrome insets ({observed})"
                )
                continue
        if usable:
            continue
        if not matching:
            failures.append(f"expected child class {expected!r}, not found")
            continue
        failures.append(
            f"child class {expected!r} exists but none are visible, non-zero, "
            "and contained by the main client rectangle"
        )
    return failures


def hit_test(x: int, y: int) -> str:
    """Which window owns the pixel at (x, y) — i.e. who gets the click."""
    return class_name(user32.WindowFromPoint(POINT(x, y)))


def launch(
    exe: Path,
    target: str | None,
    settle: float,
    log: Path | None = None,
    env: dict[str, str] | None = None,
) -> subprocess.Popen:
    args = [str(exe)] + ([target] if target else [])
    err = open(log, "wb") if log else None
    try:
        process = subprocess.Popen(
            args,
            stdout=subprocess.DEVNULL,
            stderr=err if err is not None else subprocess.DEVNULL,
            env=env,
        )
    finally:
        if err is not None:
            err.close()
    time.sleep(settle)
    if process.poll() is not None:
        sys.exit(f"markturbo exited with {process.returncode} before settling")
    return process


def kill_and_wait(process: subprocess.Popen, timeout: float = 5.0) -> int:
    """Terminate a probe process and always reap its handle."""
    if process.poll() is None:
        process.kill()
    try:
        return process.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        raise RuntimeError("probe process did not exit after termination") from None


def graceful_close(
    process: subprocess.Popen,
    hwnd: int,
    timeout: float,
) -> str | None:
    """Close through the real window lifecycle; return a failure description."""
    if process.poll() is not None:
        return f"process exited with {process.returncode} before WM_CLOSE"
    if not user32.PostMessageW(hwnd, WM_CLOSE, 0, 0):
        return f"PostMessageW(WM_CLOSE) failed: {ctypes.get_last_error()}"
    try:
        returncode = process.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        kill_and_wait(process)
        return f"process did not exit within {timeout:g}s after WM_CLOSE"
    if returncode != 0:
        return f"process exited with {returncode} after WM_CLOSE"
    return None


def log_content_failures(
    path: Path,
    forbidden: tuple[str, ...],
    *,
    required: tuple[str, ...] = (),
    label: str,
) -> list[str]:
    try:
        contents = path.read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        return [f"could not read {label} {path}: {error}"]
    failures = [
        f"{label} contains forbidden substring {substring!r} "
        f"({contents.count(substring)} occurrence(s))"
        for substring in forbidden
        if substring in contents
    ]
    failures.extend(
        f"{label} does not contain required substring {substring!r}"
        for substring in required
        if substring not in contents
    )
    return failures


def child_geometry(
    children: list[tuple[int, str, RECT, bool]],
    expected_classes: list[str],
    parent_client: RECT,
) -> dict[str, list[tuple[int, int, int, int]]]:
    return {
        expected: usable_child_rects(children, expected, parent_client)
        for expected in expected_classes
    }


def wait_for_resized_layout(
    hwnd: int,
    target_size: tuple[int, int],
    expected_classes: list[str],
    previous_geometry: dict[str, list[tuple[int, int, int, int]]],
    timeout: float,
    require_native_chrome_insets: bool,
) -> tuple[
    list[tuple[int, str, RECT, bool]] | None,
    dict[str, list[tuple[int, int, int, int]]],
    str | None,
]:
    """Wait until both the host and at least one expected child have resized."""
    deadline = time.monotonic() + timeout
    last_size = rect_size(window_rect(hwnd))
    last_child_failures: list[str] = []
    last_geometry = previous_geometry
    while time.monotonic() < deadline:
        last_size = rect_size(window_rect(hwnd))
        parent_client = client_rect(hwnd)
        children = child_windows(hwnd)
        last_child_failures = expected_child_failures(
            children,
            expected_classes,
            parent_client,
            require_native_chrome_insets,
        )
        last_geometry = child_geometry(children, expected_classes, parent_client)
        child_changed = not expected_classes or any(
            last_geometry.get(expected) != previous_geometry.get(expected)
            for expected in expected_classes
        )
        if last_size == target_size and not last_child_failures and child_changed:
            return children, last_geometry, None
        time.sleep(0.02)
    detail = (
        "; ".join(last_child_failures)
        if last_child_failures
        else "expected child bounds did not change"
    )
    return (
        None,
        last_geometry,
        f"timed out waiting for resize {target_size[0]}x{target_size[1]}; "
        f"main is {last_size[0]}x{last_size[1]}; {detail}",
    )


def run_resize_cycles(
    hwnd: int,
    expected_classes: list[str],
    cycles: int,
    timeout: float,
    require_native_chrome_insets: bool,
) -> list[str]:
    """Exercise host-to-WebView Bounds updates and verify usable child geometry."""
    if cycles == 0:
        return []

    user32.ShowWindow(hwnd, SW_RESTORE)
    time.sleep(0.1)
    original = window_rect(hwnd)
    original_size = rect_size(original)
    parent_client = client_rect(hwnd)
    children = child_windows(hwnd)
    failures = expected_child_failures(
        children,
        expected_classes,
        parent_client,
        require_native_chrome_insets,
    )
    if failures:
        return failures
    geometry = child_geometry(children, expected_classes, parent_client)

    width, height = original_size
    alternate = (
        width - 160 if width > 800 else width + 160,
        height - 120 if height > 600 else height + 120,
    )
    for cycle in range(1, cycles + 1):
        for phase, target_size in (("alternate", alternate), ("restore", original_size)):
            if not user32.SetWindowPos(
                hwnd,
                0,
                original.left,
                original.top,
                target_size[0],
                target_size[1],
                SWP_NOZORDER | SWP_NOACTIVATE,
            ):
                failures.append(
                    f"resize cycle {cycle} {phase}: SetWindowPos failed: "
                    f"{ctypes.get_last_error()}"
                )
                return failures
            _, next_geometry, failure = wait_for_resized_layout(
                hwnd,
                target_size,
                expected_classes,
                geometry,
                timeout,
                require_native_chrome_insets,
            )
            if failure is not None:
                failures.append(f"resize cycle {cycle} {phase}: {failure}")
                return failures
            geometry = next_geometry
            print(f"resize cycle {cycle} {phase}: {target_size[0]}x{target_size[1]} PASS")
    return failures
