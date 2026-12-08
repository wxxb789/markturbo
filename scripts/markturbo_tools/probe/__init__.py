"""Measure and inspect a running markturbo window.

The harness behind this repository's performance work. Everything it reports is
read from a real process on a real window — no estimates.

    python -m scripts.markturbo_tools.probe memory
    python -m scripts.markturbo_tools.probe startup

Windows only. Milestone startup measurement and `shot` require an active,
unlocked input desktop; the remaining subcommands work headless.
"""

from __future__ import annotations

import argparse
import os
import subprocess
import sys
from pathlib import Path
from statistics import median

from ..goal04 import (
    EVIDENCE_VARIANT_LABELS,
    GOAL04_BUILD_VARIANTS,
    GOAL04_TARGET,
    MODEL_FIRST_USE_EVIDENCE_SCHEMA,
    MODEL_TRANSPORT_DECISIONS,
    MODEL_TRANSPORT_DECISION_SCHEMA,
    QUIET_EVIDENCE_MAX_AGE,
    STARTUP_BUILD_SCHEMA,
    STARTUP_EVIDENCE_SCHEMA,
    STARTUP_QUIET_SCHEMA,
    STARTUP_THRESHOLD_SCHEMA,
    STARTUP_TRACE_EVENTS,
    STARTUP_TRACE_SCHEMA,
    StartupSample,
    StartupTraceReader,
    canonical_threshold_evidence,
    cmd_build_goal04,
    cmd_decide_goal04,
    evaluate_model_threshold,
    goal04_behavior,
    goal04_behavior_verification_command,
    goal04_bloat_command,
    goal04_build_command,
    goal04_host_context,
    goal04_platform_setup,
    goal04_release_profile,
    goal04_tokio_disposition,
    goal04_tree_command,
    load_build_evidence,
    load_threshold_evidence,
    milestone_comparison,
    model_first_use_cache_state,
    normalize_goal04_bloat_crates,
    normalized_quiet_evidence,
    parse_goal04_dependency_graph,
    parse_startup_trace,
    quiet_gate_failures,
    read_evidence_object,
    require_distinct_output_path,
    safe_command,
    source_state,
    startup_summary,
    summarize_startup_milestones,
    trace_milestones,
    validate_build_evidence,
    validate_model_first_use_evidence,
    validate_model_transport_decision_evidence,
    validate_quiet_evidence,
    validate_startup_evidence,
    validate_startup_quiet_evidence,
    validate_threshold_evidence,
    write_model_first_use_evidence,
    write_startup_evidence,
)
from .benchmarks import (
    cmd_formula,
    cmd_model_first_use,
    cmd_startup,
    cmd_startup_milestones,
    duration_us,
    formula_once,
    ignored_cost_once,
    model_first_use_once,
    startup_milestones_once,
    startup_once,
    summarize_formula,
    summarize_formula_comparison,
    summarize_startup,
    summarize_startup_comparison,
)
from .runtime_checks import (
    DEFAULT_FORBIDDEN_LOG_SUBSTRINGS,
    FRAME_PROBE_DOCUMENT_LINES,
    FRAME_PROBE_MAX_COMPOSITION_MS,
    FRAME_PROBE_REPEATS,
    FRAME_PROBE_SCENARIOS,
    FRAME_PROBE_SCHEMA,
    cmd_cpu,
    cmd_frame,
    cmd_memory,
    cmd_quiet,
    cmd_shot,
    cmd_windows,
    frame_composition_failure,
    frame_composition_median_ms,
    frame_probe_summary,
)
from .win32_process import (
    FILETIME,
    MAIN_WINDOW_TITLE,
    MB,
    PDH_FMT_COUNTERVALUE,
    PDH_FMT_COUNTERVALUE_UNION,
    PDH_FMT_DOUBLE,
    POINT,
    PROCESS_MEMORY_COUNTERS,
    PROCESS_QUERY_INFORMATION,
    PROCESS_VM_READ,
    RECT,
    SWP_NOACTIVATE,
    SWP_NOZORDER,
    SW_RESTORE,
    VK_F24,
    WM_CLOSE,
    DiskBusyCounter,
    ProcessMemory,
    child_geometry,
    child_windows,
    class_name,
    client_rect,
    cpu_seconds,
    expected_child_failures,
    graceful_close,
    hit_test,
    is_system_input_helper,
    kernel32,
    kill_and_wait,
    launch,
    log_content_failures,
    main_window,
    memory,
    pdh,
    performance_counter,
    performance_frequency,
    process_memory,
    psapi,
    rect_contains,
    rect_size,
    rect_tuple,
    run_resize_cycles,
    system_cpu_times,
    thread_count,
    top_windows,
    usable_child_rects,
    user32,
    wait_for_resized_layout,
    window_rect,
    window_text,
)

REPO = Path(__file__).resolve().parents[3]
DEFAULT_EXE = REPO / "target" / "release" / "markturbo.exe"


def parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        description=(__doc__ or "").split("\n")[0],
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__,
    )

    def common(subparser: argparse.ArgumentParser, *, inherited: bool = False) -> None:
        absent = argparse.SUPPRESS if inherited else None
        subparser.add_argument(
            "--exe",
            type=Path,
            default=argparse.SUPPRESS if inherited else DEFAULT_EXE,
            help="binary under test (default: target/release)",
        )
        subparser.add_argument(
            "--open",
            metavar="PATH",
            default=absent,
            help="file or folder to open; omit for the welcome screen (use . for cwd)",
        )
        subparser.add_argument(
            "--settle",
            type=float,
            default=argparse.SUPPRESS if inherited else 18.0,
            help="seconds to wait before measuring (default: 18)",
        )
        subparser.add_argument(
            "--log",
            type=Path,
            default=absent,
            help="capture the process's stderr to this file",
        )

    common(ap)
    sub = ap.add_subparsers(dest="cmd", required=True)

    common(
        sub.add_parser("memory", help="working set, private bytes, threads"),
        inherited=True,
    )

    startup = sub.add_parser("startup", help="time to a visible titled main window")
    common(startup, inherited=True)
    startup.add_argument("--compare", type=Path, help="second binary; measured A-B-B-A")
    startup.add_argument(
        "--rounds",
        type=int,
        default=10,
        help="rounds (10 means 20 samples per binary with --compare)",
    )
    startup.add_argument(
        "--warmup", type=int, default=2, help="discarded launches per binary"
    )
    startup.add_argument(
        "--timeout", type=float, default=30.0, help="seconds allowed for one launch"
    )
    startup.add_argument(
        "--milestones",
        action="store_true",
        help="measure app-acknowledged ready, paint and input milestones",
    )
    startup.add_argument("--label", help="content-free label for --exe evidence")
    startup.add_argument(
        "--compare-label", help="content-free label for --compare evidence"
    )
    startup.add_argument(
        "--cache-state",
        choices=("warm", "fresh-profile"),
        default="warm",
        help="warm reuses isolated profiles; fresh-profile resets profiles without claiming OS cold",
    )
    startup.add_argument("--evidence", type=Path, help="write milestone evidence JSON")
    startup.add_argument(
        "--build-evidence",
        type=Path,
        help="build manifest for --exe from build-goal04",
    )
    startup.add_argument(
        "--compare-build-evidence",
        type=Path,
        help="build manifest for --compare from build-goal04",
    )
    startup.add_argument(
        "--threshold-evidence",
        type=Path,
        help="owner-approved materiality threshold for full/no-model evidence",
    )
    startup.add_argument(
        "--quiet-evidence",
        type=Path,
        help="passing JSON emitted by the quiet subcommand",
    )
    startup.add_argument(
        "--idle-settle",
        type=float,
        default=1.0,
        help="seconds after input acknowledgement before idle counters",
    )

    build = sub.add_parser(
        "build-goal04",
        help="fresh-build one source-bound Goal 04 measurement artifact",
    )
    build.add_argument("--variant", choices=tuple(GOAL04_BUILD_VARIANTS), required=True)
    build.add_argument("--target-dir", type=Path, required=True)
    build.add_argument("--evidence", type=Path, required=True)

    decision = sub.add_parser(
        "decide-goal04",
        help="bind the owner-approved model-transport decision to both cache-mode runs",
    )
    decision.add_argument("--warm-evidence", type=Path, required=True)
    decision.add_argument("--fresh-profile-evidence", type=Path, required=True)
    decision.add_argument("--decision", choices=MODEL_TRANSPORT_DECISIONS, required=True)
    decision.add_argument("--owner-approved", action="store_true")
    decision.add_argument("--evidence", type=Path, required=True)

    formula = sub.add_parser("formula", help="first-formula A-B-B-A comparison")
    formula.add_argument(
        "--exe",
        type=Path,
        required=True,
        help="prebuilt open_document_cost test executable",
    )
    formula.add_argument(
        "--compare", type=Path, help="second test executable; measured A-B-B-A"
    )
    formula.add_argument(
        "--font-dir",
        type=Path,
        help="optional complete KaTeX override; omit to measure embedded fonts",
    )
    formula.add_argument("--rounds", type=int, default=10)
    formula.add_argument("--warmup", type=int, default=2)
    formula.add_argument("--timeout", type=float, default=30.0)

    model = sub.add_parser(
        "model-first-use",
        help="full-build model transport initialization plus first loopback request",
    )
    model.add_argument(
        "--exe",
        type=Path,
        required=True,
        help="prebuilt model_first_use_cost test executable",
    )
    model.add_argument(
        "--app-exe",
        type=Path,
        help="full application executable from the same source build",
    )
    model.add_argument(
        "--build-evidence", type=Path, help="model-first-use test build manifest"
    )
    model.add_argument(
        "--app-build-evidence", type=Path, help="full application build manifest"
    )
    model.add_argument(
        "--quiet-evidence", type=Path, help="fresh passing Goal 04 quiet evidence"
    )
    model.add_argument(
        "--evidence", type=Path, help="write hash-bound model first-use evidence"
    )
    model.add_argument("--rounds", type=int, default=10)
    model.add_argument("--warmup", type=int, default=2)
    model.add_argument("--timeout", type=float, default=30.0)

    cpu = sub.add_parser("cpu", help="CPU over a series of windows")
    common(cpu, inherited=True)
    cpu.add_argument("--window", type=float, default=5.0, help="seconds per sample")
    cpu.add_argument("--samples", type=int, default=12, help="number of samples")

    frame = sub.add_parser(
        "frame",
        help="Goal 21 lane 21-E frame probe: banner, sidebar and card windows",
    )
    frame.add_argument("--exe", type=Path, default=DEFAULT_EXE)
    frame.add_argument(
        "--fixture",
        type=Path,
        default=REPO / "fixtures" / "perf" / "large-10k.md",
        help="the 10,000-line document open in Split (default: fixtures/perf/large-10k.md)",
    )
    frame.add_argument(
        "--out",
        type=Path,
        default=REPO / "target" / "frame-probe.json",
        help="the JSON report the probe writes",
    )
    frame.add_argument("--log", type=Path, help="stderr log; default beside the report")
    frame.add_argument(
        "--timeout",
        type=float,
        default=180.0,
        help="seconds before the run is killed (default: 180)",
    )

    quiet = sub.add_parser("quiet", help="host CPU/disk gate for A/B measurements")
    quiet.add_argument("--samples", type=int, default=60, help="number of samples")
    quiet.add_argument("--interval", type=float, default=1.0, help="seconds per sample")
    quiet.add_argument(
        "--wait-seconds",
        type=float,
        default=0.0,
        help="wait up to this long for a passing rolling window",
    )
    quiet.add_argument("--max-cpu-median", type=float, default=5.0)
    quiet.add_argument("--max-cpu-p95", type=float, default=10.0)
    quiet.add_argument("--max-disk-median", type=float, default=2.0)
    quiet.add_argument("--max-disk-p95", type=float, default=10.0)
    quiet.add_argument("--evidence", type=Path, help="write PASS or FAIL evidence JSON")

    windows = sub.add_parser("windows", help="child windows and hit testing")
    common(windows, inherited=True)
    windows.add_argument(
        "--expect-top-level",
        type=int,
        metavar="COUNT",
        help="fail unless COUNT top-level windows belong to the process, hidden included",
    )
    windows.add_argument(
        "--expect-child-class",
        action="append",
        default=[],
        metavar="CLASS",
        help=(
            "require a visible, non-zero child of CLASS inside the main client; "
            "may be repeated"
        ),
    )
    windows.add_argument(
        "--expect-native-chrome-insets",
        action="store_true",
        help=(
            "require every expected child to leave positive top and bottom "
            "insets for native chrome"
        ),
    )
    windows.add_argument(
        "--forbid-log-substring",
        action="append",
        default=[],
        metavar="TEXT",
        help=(
            "additional stderr text that fails acceptance; "
            "'RefCell already borrowed' is always forbidden"
        ),
    )
    windows.add_argument(
        "--resize-cycles",
        type=int,
        default=2,
        metavar="COUNT",
        help="alternate and restore the main-window size COUNT times (default: 2)",
    )
    windows.add_argument(
        "--lifecycle-timeout",
        type=float,
        default=5.0,
        metavar="SECONDS",
        help="timeout for each resize and graceful WM_CLOSE (default: 5)",
    )

    shot = sub.add_parser("shot", help="screenshot the window")
    common(shot, inherited=True)
    shot.add_argument("-o", "--out", default="shot.png")
    return ap


def main(argv: list[str] | None = None) -> int:
    if sys.platform != "win32":
        print(
            "probe requires Win32 process and window APIs; it is Windows-only.",
            file=sys.stderr,
        )
        return 2

    a = parser().parse_args(argv)
    if hasattr(a, "exe") and not a.exe.is_file():
        sys.exit(f"{a.exe} not found — cargo build --release first")
    handlers = {
        "startup": cmd_startup,
        "build-goal04": cmd_build_goal04,
        "decide-goal04": cmd_decide_goal04,
        "formula": cmd_formula,
        "model-first-use": cmd_model_first_use,
        "memory": cmd_memory,
        "cpu": cmd_cpu,
        "frame": cmd_frame,
        "quiet": cmd_quiet,
        "windows": cmd_windows,
        "shot": cmd_shot,
    }
    handlers[a.cmd](a)
    return 0


__all__ = [
    "DEFAULT_EXE",
    "DEFAULT_FORBIDDEN_LOG_SUBSTRINGS",
    "DiskBusyCounter",
    "EVIDENCE_VARIANT_LABELS",
    "FILETIME",
    "FRAME_PROBE_DOCUMENT_LINES",
    "FRAME_PROBE_MAX_COMPOSITION_MS",
    "FRAME_PROBE_REPEATS",
    "FRAME_PROBE_SCENARIOS",
    "FRAME_PROBE_SCHEMA",
    "GOAL04_BUILD_VARIANTS",
    "GOAL04_TARGET",
    "MAIN_WINDOW_TITLE",
    "MB",
    "MODEL_FIRST_USE_EVIDENCE_SCHEMA",
    "MODEL_TRANSPORT_DECISIONS",
    "MODEL_TRANSPORT_DECISION_SCHEMA",
    "PDH_FMT_COUNTERVALUE",
    "PDH_FMT_COUNTERVALUE_UNION",
    "PDH_FMT_DOUBLE",
    "POINT",
    "PROCESS_MEMORY_COUNTERS",
    "PROCESS_QUERY_INFORMATION",
    "PROCESS_VM_READ",
    "ProcessMemory",
    "QUIET_EVIDENCE_MAX_AGE",
    "RECT",
    "REPO",
    "STARTUP_BUILD_SCHEMA",
    "STARTUP_EVIDENCE_SCHEMA",
    "STARTUP_QUIET_SCHEMA",
    "STARTUP_THRESHOLD_SCHEMA",
    "STARTUP_TRACE_EVENTS",
    "STARTUP_TRACE_SCHEMA",
    "SWP_NOACTIVATE",
    "SWP_NOZORDER",
    "SW_RESTORE",
    "StartupSample",
    "StartupTraceReader",
    "VK_F24",
    "WM_CLOSE",
    "canonical_threshold_evidence",
    "child_geometry",
    "child_windows",
    "class_name",
    "client_rect",
    "cmd_build_goal04",
    "cmd_cpu",
    "cmd_decide_goal04",
    "cmd_formula",
    "cmd_frame",
    "cmd_memory",
    "cmd_model_first_use",
    "cmd_quiet",
    "cmd_shot",
    "cmd_startup",
    "cmd_startup_milestones",
    "cmd_windows",
    "cpu_seconds",
    "duration_us",
    "evaluate_model_threshold",
    "expected_child_failures",
    "formula_once",
    "frame_composition_failure",
    "frame_composition_median_ms",
    "frame_probe_summary",
    "goal04_behavior",
    "goal04_behavior_verification_command",
    "goal04_bloat_command",
    "goal04_build_command",
    "goal04_host_context",
    "goal04_platform_setup",
    "goal04_release_profile",
    "goal04_tokio_disposition",
    "goal04_tree_command",
    "graceful_close",
    "hit_test",
    "ignored_cost_once",
    "is_system_input_helper",
    "kernel32",
    "kill_and_wait",
    "launch",
    "load_build_evidence",
    "load_threshold_evidence",
    "log_content_failures",
    "main",
    "main_window",
    "median",
    "memory",
    "milestone_comparison",
    "model_first_use_cache_state",
    "model_first_use_once",
    "normalize_goal04_bloat_crates",
    "normalized_quiet_evidence",
    "os",
    "parse_goal04_dependency_graph",
    "parse_startup_trace",
    "parser",
    "pdh",
    "performance_counter",
    "performance_frequency",
    "process_memory",
    "psapi",
    "quiet_gate_failures",
    "read_evidence_object",
    "rect_contains",
    "rect_size",
    "rect_tuple",
    "require_distinct_output_path",
    "run_resize_cycles",
    "safe_command",
    "source_state",
    "startup_milestones_once",
    "startup_once",
    "startup_summary",
    "subprocess",
    "summarize_formula",
    "summarize_formula_comparison",
    "summarize_startup",
    "summarize_startup_comparison",
    "summarize_startup_milestones",
    "sys",
    "system_cpu_times",
    "thread_count",
    "top_windows",
    "trace_milestones",
    "usable_child_rects",
    "user32",
    "validate_build_evidence",
    "validate_model_first_use_evidence",
    "validate_model_transport_decision_evidence",
    "validate_quiet_evidence",
    "validate_startup_evidence",
    "validate_startup_quiet_evidence",
    "validate_threshold_evidence",
    "wait_for_resized_layout",
    "window_rect",
    "window_text",
    "write_model_first_use_evidence",
    "write_startup_evidence",
]
