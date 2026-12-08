"""Frame, memory, CPU, quiet-gate, window-acceptance, and screenshot commands."""

from __future__ import annotations

import argparse
import ctypes
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
import time
from collections import deque
from datetime import UTC, datetime
from pathlib import Path
from statistics import median

from ..goal04 import (
    STARTUP_QUIET_SCHEMA,
    goal04_host_context,
    quiet_gate_failures,
    safe_command,
    source_state,
    validate_quiet_evidence,
)
from ..metrics import nearest_rank_percentile
from .win32_process import (
    MAIN_WINDOW_TITLE,
    POINT,
    DiskBusyCounter,
    child_windows,
    class_name,
    client_rect,
    cpu_seconds,
    expected_child_failures,
    graceful_close,
    hit_test,
    is_system_input_helper,
    kill_and_wait,
    launch,
    log_content_failures,
    main_window,
    memory,
    process_memory,
    run_resize_cycles,
    system_cpu_times,
    thread_count,
    top_windows,
    user32,
    window_rect,
    window_text,
)


DEFAULT_FORBIDDEN_LOG_SUBSTRINGS = ("RefCell already borrowed",)
FRAME_PROBE_SCHEMA = "markturbo-frame-probe/1"
FRAME_PROBE_SCENARIOS = (
    "banner-reveal",
    "sidebar-collapse",
    "sidebar-expand",
    "card-enter",
    "card-exit",
)
# The amendment's repeat count; a report for another count is not its measurement.
FRAME_PROBE_REPEATS = 20
# The amendment's fixture is exactly this many lines; a smaller document is not
# the measurement it names.
FRAME_PROBE_DOCUMENT_LINES = 10_000
# A desktop that presents frames composes at least every display refresh; the
# gate's own absolute bound is one frame above 33 ms.
FRAME_PROBE_MAX_COMPOSITION_MS = 33.0


def cmd_memory(a: argparse.Namespace) -> None:
    process = launch(a.exe, a.open, a.settle, a.log)
    try:
        sample = process_memory(process.pid)
        print(f"working set {sample.working_set_mb:8.1f} MB")
        print(f"private     {sample.private_mb:8.1f} MB")
        print(f"peak        {sample.peak_working_set_mb:8.1f} MB")
        print(f"page faults {sample.page_faults:8d}")
        print(f"threads     {thread_count(process.pid):8d}")
    finally:
        kill_and_wait(process)


def _frame_number(value: object) -> bool:
    """Whether `value` is a real, finite measurement (not a bool)."""
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
        and value >= 0
    )


def _frame_count(value: object) -> bool:
    """Whether `value` is a whole, non-negative count."""
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def frame_composition_median_ms(waits: int = 24) -> float | None:
    """Median `DwmFlush` wait: one display composition on a presenting desktop."""
    if sys.platform != "win32":
        return None
    try:
        dwmapi = ctypes.WinDLL("dwmapi", use_last_error=True)
        samples: list[float] = []
        for _ in range(waits):
            started = time.perf_counter()
            if dwmapi.DwmFlush() != 0:
                return None
            samples.append((time.perf_counter() - started) * 1000)
    except OSError:
        return None
    return median(samples[4:])


def frame_composition_failure(median_ms: float | None) -> str | None:
    """Why a session cannot produce this measurement, `None` when it can."""
    if median_ms is None:
        return "the desktop's composition clock could not be read"
    if median_ms > FRAME_PROBE_MAX_COMPOSITION_MS:
        return (
            f"the desktop composes every {median_ms:.2f}ms "
            f"(limit {FRAME_PROBE_MAX_COMPOSITION_MS:g}ms): the probe would "
            "measure the session's refresh, not the app's frame cost"
        )
    return None


def _frame_stats(value: object) -> bool:
    """Whether one `p50`/`p95`/`max` block holds three measurements."""
    return isinstance(value, dict) and all(
        _frame_number(value.get(key)) for key in ("p50", "p95", "max")
    )


def frame_probe_summary(report: dict[str, object]) -> tuple[list[str], bool]:
    """One frame-probe report as print-ready lines, and whether it is usable."""
    repeats = report.get("repeats")
    document = report.get("document")
    lines = [
        f"schema {report.get('schema')}  repeats {repeats}  "
        f"layout {report.get('layout')}  presented {report.get('presented')}"
    ]
    if isinstance(document, dict):
        lines.append(f"document {document.get('lines')} lines, view {document.get('view')}")
    blocked = report.get("blocked")
    if blocked:
        lines.append(f"BLOCKED: {blocked}")
        return lines, False
    usable = (
        report.get("schema") == FRAME_PROBE_SCHEMA
        and report.get("presented") is True
        and repeats == FRAME_PROBE_REPEATS
        and isinstance(document, dict)
        and document.get("view") == "split"
        and _frame_number(document.get("lines"))
        and document.get("lines") >= FRAME_PROBE_DOCUMENT_LINES
    )
    scenarios = report.get("scenarios")
    entries = (
        {
            entry.get("scenario"): entry
            for entry in scenarios
            if isinstance(entry, dict)
        }
        if isinstance(scenarios, list)
        else {}
    )
    for name in FRAME_PROBE_SCENARIOS:
        entry = entries.get(name)
        if not isinstance(entry, dict):
            lines.append(f"{name:<18} MISSING")
            usable = False
            continue
        windows = entry.get("windows")
        with_frames = entry.get("windows_with_frames")
        incomplete = entry.get("windows_incomplete")
        window_ms = entry.get("window_ms")
        animated = _frame_number(window_ms) and window_ms > 0
        measured = _frame_stats(entry.get("interval_ms" if animated else "first_frame_ms"))
        complete = (
            _frame_count(windows)
            and windows == repeats
            and _frame_count(with_frames)
            and with_frames == windows
            and _frame_count(incomplete)
            and incomplete == 0
            and measured
        )
        usable = usable and complete
        interval = entry.get("interval_ms")
        interval = interval if isinstance(interval, dict) else {}
        first = entry.get("first_frame_ms")
        first = first if isinstance(first, dict) else {}
        lines.append(
            f"{name:<18} windows {with_frames}/{windows}  frames {entry.get('frames')}  "
            f"p50 {interval.get('p50')}  p95 {interval.get('p95')}  "
            f"max {interval.get('max')}  first p95 {first.get('p95')}"
        )
    return lines, usable


def cmd_frame(a: argparse.Namespace) -> None:
    """Run the Goal 21 lane 21-E frame probe on a release build."""
    if not a.fixture.is_file():
        sys.exit(f"{a.fixture} not found")
    composition = frame_composition_median_ms()
    failure = frame_composition_failure(composition)
    if failure is not None:
        sys.exit(f"frame probe BLOCKED: {failure}")
    print(f"composition median {composition:.2f}ms")
    a.out.parent.mkdir(parents=True, exist_ok=True)
    a.out.unlink(missing_ok=True)
    log = a.log or a.out.with_suffix(".log")
    log.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="mt-frame-probe-") as root:
        data_root = Path(root) / "data"
        config_root = Path(root) / "config"
        data_root.mkdir()
        config_root.mkdir()
        environment = dict(os.environ)
        environment["MT_FRAME_PROBE"] = "1"
        environment["MT_FRAME_PROBE_OUT"] = str(a.out)
        environment["MARKTURBO_DATA_DIR"] = str(data_root)
        environment["MARKTURBO_CONFIG_DIR"] = str(config_root)
        with open(log, "wb") as err:
            process = subprocess.Popen(
                [str(a.exe), str(a.fixture)],
                stdout=subprocess.DEVNULL,
                stderr=err,
                env=environment,
            )
        try:
            returncode = process.wait(timeout=a.timeout)
        except subprocess.TimeoutExpired:
            sys.exit(f"frame probe did not finish within {a.timeout:g}s; see {log}")
        finally:
            if process.poll() is None:
                kill_and_wait(process)
        if returncode != 0:
            sys.exit(f"frame probe exited with {returncode}; see {log}")
    if not a.out.is_file():
        sys.exit(f"frame probe wrote no report; see {log}")
    try:
        report = json.loads(a.out.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        sys.exit(f"frame probe wrote an unreadable report ({error}); see {log}")
    if not isinstance(report, dict):
        sys.exit(f"frame probe wrote a report that is not an object; see {log}")
    lines, usable = frame_probe_summary(report)
    print("\n".join(lines))
    print(f"report {a.out}")
    if not usable:
        sys.exit("frame probe: not a measurement (BLOCKED or a scenario without frames)")


def cmd_cpu(a: argparse.Namespace) -> None:
    """CPU over a series of windows."""
    process = launch(a.exe, a.open, a.settle, a.log)
    try:
        prev, prev_wall = cpu_seconds(process.pid), time.monotonic()
        samples = []
        for _ in range(a.samples):
            time.sleep(a.window)
            now, wall = cpu_seconds(process.pid), time.monotonic()
            samples.append((now - prev) / (wall - prev_wall) * 100)
            prev, prev_wall = now, wall
        print(f"{a.window:.0f}s windows, per cent of one core:")
        print("  " + "  ".join(f"{sample:5.1f}" for sample in samples))
        tail = samples[len(samples) // 2 :]
        print(f"steady state (second half): {sum(tail) / len(tail):.1f}%")
        ws, _, _ = memory(process.pid)
        print(f"working set: {ws:.1f} MB")
    finally:
        kill_and_wait(process)


def cmd_quiet(a: argparse.Namespace) -> None:
    """Fail unless the host is quiet enough for a small A/B decision."""
    if a.samples < 2:
        sys.exit("--samples must be at least 2")
    if a.interval <= 0:
        sys.exit("--interval must be greater than zero")

    host_context: dict[str, object] | None = None
    if a.evidence is not None:
        from ..native.runtime import HarnessBlocked, HarnessFailure

        try:
            host_context = goal04_host_context()
        except HarnessBlocked as error:
            sys.exit(f"quiet evidence preflight BLOCKED: {error.code}")
        except HarnessFailure as error:
            sys.exit(f"quiet evidence preflight failed: {error.code}")

    idle, kernel, user = system_cpu_times()
    cpu_samples: deque[float] = deque(maxlen=a.samples)
    disk_samples: deque[float] = deque(maxlen=a.samples)
    max_intervals = a.samples
    if a.wait_seconds:
        max_intervals = max(a.samples, int(a.wait_seconds / a.interval))
    waited = 0.0
    last_failures: list[str] = []
    with DiskBusyCounter() as disk:
        for _ in range(max_intervals):
            time.sleep(a.interval)
            waited += a.interval
            next_idle, next_kernel, next_user = system_cpu_times()
            total = (next_kernel - kernel) + (next_user - user)
            busy = total - (next_idle - idle)
            cpu_samples.append(max(0.0, min(100.0, busy / total * 100)))
            disk_samples.append(disk.sample())
            idle, kernel, user = next_idle, next_kernel, next_user
            if len(cpu_samples) < a.samples:
                continue
            last_failures = quiet_gate_failures(
                list(cpu_samples),
                list(disk_samples),
                a.max_cpu_median,
                a.max_cpu_p95,
                a.max_disk_median,
                a.max_disk_p95,
            )
            if not last_failures:
                break

    cpu = list(cpu_samples)
    disk_values = list(disk_samples)
    cpu_median = median(cpu)
    cpu_p95 = nearest_rank_percentile(cpu, 0.95)
    disk_median = median(disk_values)
    disk_p95 = nearest_rank_percentile(disk_values, 0.95)
    print(f"quiet gate: {a.samples} x {a.interval:g}s rolling window")
    print(f"  waited {waited:.0f}s")
    print(f"  CPU   median {cpu_median:.2f}%  p95 {cpu_p95:.2f}%")
    print(f"  disk  median {disk_median:.2f}%  p95 {disk_p95:.2f}%")
    status = "FAIL" if last_failures else "PASS"
    if a.evidence is not None:
        evidence = {
            "schema": STARTUP_QUIET_SCHEMA,
            "created_at": datetime.now(UTC).isoformat(),
            "status": status,
            "command": safe_command(),
            "source": source_state(),
            "host": host_context,
            "window": {"samples": a.samples, "interval_seconds": a.interval},
            "waited_seconds": waited,
            "thresholds": {
                "max_cpu_median_percent": a.max_cpu_median,
                "max_cpu_p95_percent": a.max_cpu_p95,
                "max_disk_median_percent": a.max_disk_median,
                "max_disk_p95_percent": a.max_disk_p95,
            },
            "samples": {"cpu_percent": cpu, "disk_percent": disk_values},
            "summary": {
                "cpu_median_percent": cpu_median,
                "cpu_p95_percent": cpu_p95,
                "disk_median_percent": disk_median,
                "disk_p95_percent": disk_p95,
            },
            "failures": last_failures,
        }
        from ..native.runtime import write_evidence

        write_evidence(a.evidence, evidence, validate_quiet_evidence)
    if last_failures:
        for failure in last_failures:
            print(f"  FAIL  {failure}")
        raise SystemExit(1)
    print("  PASS")


def cmd_windows(a: argparse.Namespace) -> None:
    if a.expect_top_level is not None and a.expect_top_level < 0:
        sys.exit("--expect-top-level cannot be negative")
    if a.expect_native_chrome_insets and not a.expect_child_class:
        sys.exit("--expect-native-chrome-insets requires --expect-child-class")
    if a.resize_cycles < 0:
        sys.exit("--resize-cycles cannot be negative")
    if a.lifecycle_timeout <= 0:
        sys.exit("--lifecycle-timeout must be greater than zero")

    temporary_log = a.log is None
    if temporary_log:
        handle = tempfile.NamedTemporaryFile(
            prefix="markturbo-probe-", suffix=".log", delete=False
        )
        log_path = Path(handle.name)
        handle.close()
    else:
        log_path = a.log

    probe_root = tempfile.TemporaryDirectory(
        prefix="markturbo-probe-data-", ignore_cleanup_errors=True
    )
    probe_root_dir = Path(probe_root.name)
    runtime_data_dir = probe_root_dir / "data"
    executable_dir = probe_root_dir / "bin"
    executable_dir.mkdir()
    probe_exe = Path(shutil.copy2(a.exe, executable_dir / a.exe.name))
    companion = a.exe.parent / "nsh"
    if companion.is_dir():
        shutil.copytree(companion, executable_dir / "nsh")
    env = os.environ.copy()
    env["MARKTURBO_DATA_DIR"] = str(runtime_data_dir)
    local_appdata = probe_root_dir / "localappdata"
    local_appdata.mkdir()
    env["LOCALAPPDATA"] = str(local_appdata)
    env["RUST_LOG"] = "info"
    executable_webview_data = probe_exe.with_name(f"{probe_exe.name}.WebView2")

    failures: list[str] = []
    process: subprocess.Popen | None = None
    app_log_path: Path | None = None
    try:
        process = launch(probe_exe, a.open, a.settle, log_path, env)
        app_log_path = runtime_data_dir / "logs" / f"markturbo-{process.pid}.log"
        hwnd = main_window(process.pid)
        if hwnd is None:
            failures.append(f"no visible top-level window titled {MAIN_WINDOW_TITLE!r}")
        else:
            rect = window_rect(hwnd)
            client = client_rect(hwnd)
            print(
                f"main window  {rect.left},{rect.top} to {rect.right},{rect.bottom}  "
                f"({class_name(hwnd)}) title={window_text(hwnd)!r}"
            )
            print(
                f"main client  {client.left},{client.top} to "
                f"{client.right},{client.bottom}"
            )
            tops = top_windows(process.pid)
            print(f"process-owned top-level windows: {len(tops)}")
            for top in tops:
                tr = window_rect(top)
                print(
                    f"  {class_name(top):<34} {tr.left:>5},{tr.top:<5} "
                    f"{tr.right - tr.left:>5}x{tr.bottom - tr.top:<5} "
                    f"visible={bool(user32.IsWindowVisible(top))} "
                    f"title={window_text(top)!r}"
                )

            application_tops = [top for top in tops if not is_system_input_helper(top)]
            if a.expect_top_level == 1:
                if len(application_tops) != 1 or application_tops[0] != hwnd:
                    failures.append(
                        "expected the titled main window to be the process's "
                        "only application top-level window, found "
                        f"{len(application_tops)}"
                    )
            elif (
                a.expect_top_level is not None
                and len(application_tops) != a.expect_top_level
            ):
                failures.append(
                    f"expected {a.expect_top_level} application top-level "
                    f"window(s), found {len(application_tops)}"
                )

            user32.SetForegroundWindow(hwnd)
            time.sleep(0.25)
            children = child_windows(hwnd)
            print(f"child windows: {len(children)}")
            for _, cls, cr, visible in children:
                print(
                    f"  {cls:<34} {cr.left:>5},{cr.top:<5} "
                    f"{cr.right - cr.left:>5}x{cr.bottom - cr.top:<5} "
                    f"visible={visible}"
                )

            child_failures = expected_child_failures(
                children,
                a.expect_child_class,
                client,
                a.expect_native_chrome_insets,
            )
            failures.extend(child_failures)

            x = rect.left + int((rect.right - rect.left) * 0.2) + 40
            print(f"\nhit test down x={x}:")
            for dy in (50, 60, 70, 75, 80, 85, 90, 100, 140, 220):
                print(f"  y+{dy:<4} -> {hit_test(x, rect.top + dy)}")

            if not child_failures:
                failures.extend(
                    run_resize_cycles(
                        hwnd,
                        a.expect_child_class,
                        a.resize_cycles,
                        a.lifecycle_timeout,
                        a.expect_native_chrome_insets,
                    )
                )

            shutdown_failure = graceful_close(process, hwnd, a.lifecycle_timeout)
            if shutdown_failure is not None:
                failures.append(shutdown_failure)
            else:
                print("shutdown: WM_CLOSE -> exit 0 PASS")
    finally:
        if process is not None:
            kill_and_wait(process)
        forbidden = tuple(
            dict.fromkeys(DEFAULT_FORBIDDEN_LOG_SUBSTRINGS + tuple(a.forbid_log_substring))
        )
        stderr_failures = log_content_failures(log_path, forbidden, label="stderr log")
        failures.extend(stderr_failures)
        if not stderr_failures:
            print(f"stderr scan: {len(forbidden)} forbidden substring(s) absent PASS")

        if app_log_path is None or process is None:
            failures.append("process did not launch, so no application log was available")
        else:
            app_log_failures = log_content_failures(
                app_log_path,
                forbidden,
                required=(f"pid={process.pid};",),
                label="application log",
            )
            failures.extend(app_log_failures)
            if not app_log_failures:
                print(
                    "application log scan: startup record present and "
                    f"{len(forbidden)} forbidden substring(s) absent PASS"
                )
        webview_data_dir = local_appdata / "com.markturbo.app" / "WebView2"
        if webview_data_dir.is_dir() and any(webview_data_dir.iterdir()):
            print(f"WebView data: {webview_data_dir} PASS")
        else:
            print("WebView data: not created by this native-layout launch")
        if executable_webview_data.exists():
            failures.append(
                "WebView data was created beside the executable: "
                f"{executable_webview_data}"
            )
        if temporary_log:
            try:
                log_path.unlink(missing_ok=True)
            except OSError as error:
                failures.append(f"could not remove temporary stderr log: {error}")
        probe_root.cleanup()

    if failures:
        print("\nacceptance: FAIL")
        for failure in failures:
            print(f"  {failure}")
        raise SystemExit(1)
    print("\nacceptance: PASS")


def cmd_shot(a: argparse.Namespace) -> None:
    """Screenshot the window."""
    from PIL import ImageGrab

    process = launch(a.exe, a.open, a.settle, a.log)
    try:
        hwnd = main_window(process.pid)
        if hwnd is None:
            sys.exit("no visible top-level window")
        user32.SetForegroundWindow(hwnd)
        time.sleep(1.5)
        rect = window_rect(hwnd)
        cx, cy = (rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2
        owner = user32.WindowFromPoint(POINT(cx, cy))
        root = user32.GetAncestor(owner, 2)  # GA_ROOT
        if root != hwnd:
            sys.exit(
                f"another window ({class_name(owner)}) covers the centre of "
                "markturbo's window; a screen capture would show it instead. "
                "Bring markturbo to the front, or use `windows` / `memory`, "
                "which do not need an unobstructed view."
            )
        image = ImageGrab.grab(bbox=(rect.left, rect.top, rect.right, rect.bottom))
        out = Path(a.out)
        out.parent.mkdir(parents=True, exist_ok=True)
        image.save(out)
        print(f"captured {out}  ({image.width}x{image.height})")
    finally:
        kill_and_wait(process)
