"""Startup, formula, and model first-use probe commands."""

from __future__ import annotations

import argparse
import re
import shutil
import sys
import tempfile
import time
import uuid
from contextlib import ExitStack, nullcontext
from datetime import UTC, datetime
from pathlib import Path
from statistics import median

from ..goal04 import (
    EVIDENCE_VARIANT_LABELS,
    STARTUP_TRACE_EVENTS,
    StartupSample,
    StartupTraceEvent,
    StartupTraceReader,
    require_distinct_output_path,
    trace_milestones,
)
from ..metrics import (
    AbbaComparison,
    inclusive_p95,
    measure_abba,
    measure_abba_samples,
    nearest_rank_percentile,
)
from .win32_process import (
    VK_F24,
    kill_and_wait,
    main_window,
    performance_counter,
    performance_frequency,
    process_memory,
    thread_count,
)


def _probe_module():
    return sys.modules[__package__ or "scripts.markturbo_tools.probe"]


def startup_once(exe: Path, target: str | None, timeout: float) -> float:
    """Milliseconds from process creation until the titled window is visible."""
    probe = _probe_module()
    args = [str(exe)] + ([target] if target else [])
    start = time.perf_counter()
    process = probe.subprocess.Popen(
        args, stdout=probe.subprocess.DEVNULL, stderr=probe.subprocess.DEVNULL
    )
    try:
        deadline = start + timeout
        while time.perf_counter() < deadline:
            if process.poll() is not None:
                sys.exit(f"{exe} exited with {process.returncode} before opening a window")
            hwnd = main_window(process.pid)
            if hwnd is not None:
                return (time.perf_counter() - start) * 1000
            time.sleep(0.005)
        sys.exit(f"{exe} did not open a titled window within {timeout:g}s")
    finally:
        kill_and_wait(process)


def startup_milestones_once(
    exe: Path,
    target: str | None,
    timeout: float,
    *,
    win32: object,
    parent_context: object,
    idle_settle: float,
    profile_root: Path | None = None,
) -> StartupSample:
    """Measure named startup milestones with app-side QPC acknowledgements."""
    from ..native.runtime import security_context_failure

    probe = _probe_module()
    frequency = performance_frequency()
    nonce = uuid.uuid4().hex
    root_context = (
        tempfile.TemporaryDirectory(prefix="markturbo-startup-")
        if profile_root is None
        else nullcontext(profile_root)
    )
    with root_context as directory:
        root = Path(directory).resolve()
        trace_path = root / f"startup-{nonce}.jsonl"
        data_root = root / "data"
        config_root = root / "config"
        data_root.mkdir(exist_ok=True)
        config_root.mkdir(exist_ok=True)
        env = probe.os.environ.copy()
        for secret in ("ANTHROPIC_API_KEY", "OPENAI_API_KEY", "MARKTURBO_TRANSLATE_MODEL"):
            env.pop(secret, None)
        env.update(
            {
                "MARKTURBO_DATA_DIR": str(data_root),
                "MARKTURBO_CONFIG_DIR": str(config_root),
                "MARKTURBO_STARTUP_TRACE": str(trace_path),
                "MARKTURBO_STARTUP_NONCE": nonce,
                "RUST_LOG": "warn",
            }
        )
        args = [str(exe)] + ([target] if target else [])
        trace = StartupTraceReader(trace_path, nonce=nonce, pid=0, frequency=frequency)
        start_counter = performance_counter()
        process = probe.subprocess.Popen(
            args,
            stdout=probe.subprocess.DEVNULL,
            stderr=probe.subprocess.DEVNULL,
            env=env,
        )
        trace.pid = process.pid
        process_created = performance_counter()
        try:
            child_context = win32.security_context(process.pid)
            failure = security_context_failure(parent_context, child_context)
            if failure is not None:
                raise RuntimeError(failure)

            deadline = time.perf_counter() + timeout
            hwnd = None
            visible_counter = None
            input_sent = False
            events: dict[str, StartupTraceEvent] = {}
            while time.perf_counter() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(
                        f"{exe} exited with {process.returncode} before completing startup milestones"
                    )
                if hwnd is None:
                    hwnd = main_window(process.pid)
                    if hwnd is not None:
                        visible_counter = performance_counter()
                events = trace.read()
                if (
                    not input_sent
                    and hwnd is not None
                    and "first_frame_painted" in events
                ):
                    win32.send_key(hwnd, VK_F24)
                    input_sent = True
                if input_sent and "first_input_handled" in events:
                    break
                time.sleep(0.002)
            else:
                missing = [name for name in STARTUP_TRACE_EVENTS if name not in events]
                if hwnd is None:
                    missing.append("window_visible")
                raise RuntimeError(
                    f"{exe} did not complete startup milestones within {timeout:g}s; "
                    f"missing {', '.join(missing) or 'input acknowledgement'}"
                )

            if visible_counter is None:
                raise RuntimeError(f"{exe} never exposed its titled main window")
            milestones = trace_milestones(
                events,
                start_counter=start_counter,
                frequency=frequency,
            )
            initial_state = events["initial_state_ready"].detail
            if initial_state not in {"welcome", "workspace", "bare"}:
                raise RuntimeError(f"invalid initial startup state: {initial_state!r}")
            time.sleep(idle_settle)
            idle = process_memory(process.pid)
            return StartupSample(
                process_created_ms=(process_created - start_counter) / frequency * 1000,
                process_started_ms=milestones["process_started_ms"],
                initial_state_ready_ms=milestones["initial_state_ready_ms"],
                window_visible_ms=(visible_counter - start_counter) / frequency * 1000,
                first_frame_painted_ms=milestones["first_frame_painted_ms"],
                first_input_handled_ms=milestones["first_input_handled_ms"],
                initial_state=initial_state,
                idle_working_set_mb=idle.working_set_mb,
                idle_private_mb=idle.private_mb,
                peak_working_set_mb=idle.peak_working_set_mb,
                page_faults=idle.page_faults,
                threads=thread_count(process.pid),
            )
        finally:
            trace.close()
            measurement_error = sys.exception()
            try:
                kill_and_wait(process)
            except RuntimeError as cleanup_error:
                if measurement_error is None:
                    raise
                measurement_error.add_note(f"startup probe cleanup failed: {cleanup_error}")
            trace_path.unlink(missing_ok=True)


def summarize_startup(label: str, samples: list[float]) -> None:
    p95 = inclusive_p95(samples)
    print(f"{label}: {len(samples)} samples")
    print("  " + "  ".join(f"{sample:7.1f}" for sample in samples))
    print(f"  median {median(samples):.1f} ms  p95 {p95:.1f} ms")


def summarize_startup_comparison(
    a_label: str,
    b_label: str,
    comparison: AbbaComparison,
) -> None:
    """Report paired round means and B-minus-A deltas."""
    print(f"paired comparison: B - A ({len(comparison.deltas)} A-B-B-A rounds)")
    print(f"  A = {a_label}")
    print(f"  B = {b_label}")
    for index, (a_value, b_value, delta, percent) in enumerate(
        zip(
            comparison.paired_a,
            comparison.paired_b,
            comparison.deltas,
            comparison.percentages,
            strict=True,
        ),
        start=1,
    ):
        print(
            f"  round {index:>2}: A {a_value:7.1f}  B {b_value:7.1f}  "
            f"B-A {delta:+7.1f} ms {percent:+6.2f}%"
        )
    print(
        f"  median paired A {median(comparison.paired_a):.1f} ms  "
        f"B {median(comparison.paired_b):.1f} ms"
    )
    print(
        f"  median B-A {median(comparison.deltas):+.1f} ms  "
        f"{median(comparison.percentages):+.2f}%"
    )


def cmd_startup_milestones(a: argparse.Namespace, requested_exes: list[Path]) -> None:
    from ..native.lifecycle import preflight
    from ..native.runtime import HarnessBlocked, HarnessFailure, sha256_file

    probe = _probe_module()
    formal_labels = a.label in EVIDENCE_VARIANT_LABELS and (
        not a.compare or a.compare_label in EVIDENCE_VARIANT_LABELS
    )
    source_snapshot = (
        probe.source_state()
        if formal_labels or a.evidence or a.quiet_evidence is not None
        else None
    )
    host_context: dict[str, object] | None = None
    if a.evidence or a.quiet_evidence is not None:
        try:
            host_context = probe.goal04_host_context()
        except HarnessBlocked as error:
            sys.exit(f"startup milestone preflight BLOCKED: {error.code}")
        except HarnessFailure as error:
            sys.exit(f"startup milestone preflight failed: {error.code}")
    measurement_started_at = datetime.now(UTC)

    labels = [a.label or str(a.exe)]
    if a.compare:
        labels.append(a.compare_label or str(a.compare))

    builds: list[dict[str, object]] = []
    threshold: dict[str, object] | None = None
    if formal_labels:
        assert source_snapshot is not None
        build_paths = [a.build_evidence]
        if a.compare:
            build_paths.append(a.compare_build_evidence)
        try:
            builds = [
                probe.load_build_evidence(
                    path,
                    variant_name=label,
                    source=source_snapshot,
                    executable=exe,
                )
                for path, label, exe in zip(
                    build_paths, labels, requested_exes, strict=True
                )
            ]
        except ValueError as error:
            sys.exit(f"startup build evidence failed: {error}")
        if len(builds) == 2 and builds[0]["toolchain"] != builds[1]["toolchain"]:
            sys.exit("startup comparison build manifests use different Rust toolchains")

        if labels == ["full", "no-model"]:
            try:
                threshold = probe.load_threshold_evidence(
                    a.threshold_evidence,
                    source=source_snapshot,
                    checked_at=measurement_started_at,
                )
            except ValueError as error:
                sys.exit(f"startup threshold evidence failed: {error}")

    quiet_gate: dict[str, object] = {}
    if a.quiet_evidence is not None:
        try:
            quiet_gate = probe.read_evidence_object(a.quiet_evidence)
            probe.validate_startup_quiet_evidence(
                quiet_gate,
                source=source_snapshot or probe.source_state(),
                host=host_context or probe.goal04_host_context(),
                checked_at=measurement_started_at,
            )
            quiet_gate = probe.normalized_quiet_evidence(quiet_gate)
        except ValueError as error:
            sys.exit(str(error))

    with ExitStack() as resources:
        exes = requested_exes
        if builds:
            directory = Path(
                resources.enter_context(
                    tempfile.TemporaryDirectory(prefix="markturbo-startup-binaries-")
                )
            ).resolve()
            copied: list[Path] = []
            for index, (source_exe, build) in enumerate(
                zip(requested_exes, builds, strict=True)
            ):
                destination = directory / f"variant-{index}.exe"
                shutil.copy2(source_exe, destination)
                if sha256_file(destination).evidence() != build["executable"]:
                    sys.exit("startup executable changed while creating the private measurement copy")
                copied.append(destination)
            exes = copied

        preflights: list[dict[str, object]] = []
        win32 = parent_context = None
        try:
            for exe in exes:
                evidence: dict[str, object] = {"executable": {}}
                fingerprint = sha256_file(exe)
                current_win32, current_parent = preflight(
                    exe,
                    fingerprint.sha256,
                    evidence,
                    fingerprint=fingerprint,
                )
                preflights.append(evidence)
                if win32 is None:
                    win32, parent_context = current_win32, current_parent
        except HarnessBlocked as error:
            sys.exit(f"startup milestone preflight BLOCKED: {error.code}")
        except HarnessFailure as error:
            sys.exit(f"startup milestone preflight failed: {error.code}")

        assert win32 is not None and parent_context is not None
        profile_roots: list[Path | None] = []
        for _ in exes:
            if a.cache_state == "warm":
                directory = resources.enter_context(
                    tempfile.TemporaryDirectory(prefix="markturbo-startup-warm-")
                )
                profile_roots.append(Path(directory).resolve())
            else:
                profile_roots.append(None)

        def measure(index: int) -> StartupSample:
            exe = exes[index]
            try:
                return probe.startup_milestones_once(
                    exe,
                    a.open,
                    a.timeout,
                    win32=win32,
                    parent_context=parent_context,
                    idle_settle=a.idle_settle,
                    profile_root=profile_roots[index],
                )
            except (HarnessBlocked, HarnessFailure) as error:
                sys.exit(f"startup milestone input failed: {error.code}")
            except (OSError, RuntimeError, ValueError) as error:
                sys.exit(f"startup milestone measurement failed: {error}")

        for _ in range(a.warmup):
            for index in range(len(exes)):
                measure(index)

        if a.compare:
            samples_a, samples_b = measure_abba_samples(
                a.rounds,
                lambda: measure(0),
                lambda: measure(1),
            )
            probe.summarize_startup_milestones(labels[0], samples_a)
            probe.summarize_startup_milestones(labels[1], samples_b)
            print(f"paired comparison: B - A ({a.rounds} A-B-B-A rounds)")
            for field, summary in probe.milestone_comparison(samples_a, samples_b).items():
                print(
                    f"  {field.removesuffix('_ms'):<27} "
                    f"{summary['median_b_minus_a']:+7.1f}  "
                    f"{summary['median_b_minus_a_percent']:+6.2f}%"
                )
        else:
            samples_a = tuple(measure(0) for _ in range(a.rounds))
            samples_b = ()
            probe.summarize_startup_milestones(labels[0], samples_a)

        if a.evidence:
            assert source_snapshot is not None and host_context is not None
            if probe.source_state() != source_snapshot:
                sys.exit("source state changed during startup measurement")
            if any(
                sha256_file(exe).evidence() != build["executable"]
                for exe, build in zip(exes, builds, strict=True)
            ):
                sys.exit("startup executable changed during measurement")
            probe.write_startup_evidence(
                a.evidence,
                label_a=labels[0],
                samples_a=samples_a,
                cache_state=a.cache_state,
                rounds=a.rounds,
                warmup=a.warmup,
                idle_settle=a.idle_settle,
                measurement_started_at=measurement_started_at,
                source=source_snapshot,
                host=host_context,
                build_a=builds[0],
                preflight_a=preflights[0],
                quiet_gate=quiet_gate,
                threshold=threshold,
                label_b=labels[1] if a.compare else None,
                samples_b=samples_b,
                build_b=builds[1] if a.compare else None,
                preflight_b=preflights[1] if a.compare else None,
            )


def cmd_startup(a: argparse.Namespace) -> None:
    """Repeated startup measurement, optionally interleaving two binaries."""
    formal_labels = a.label in EVIDENCE_VARIANT_LABELS and (
        not a.compare or a.compare_label in EVIDENCE_VARIANT_LABELS
    )
    model_pair = bool(a.compare and "no-model" in {a.label, a.compare_label})
    if model_pair and [a.label, a.compare_label] != ["full", "no-model"]:
        sys.exit("no-model comparison requires --label full --compare-label no-model")
    decision_pair = bool(a.compare and [a.label, a.compare_label] == ["full", "no-model"])
    if a.compare and not a.milestones:
        sys.exit("paired startup comparisons require --milestones and build provenance")
    if a.compare and not formal_labels:
        sys.exit("paired milestone comparisons require recognized variant labels")
    if a.rounds < 1:
        sys.exit("--rounds must be at least 1")
    if a.warmup < 0:
        sys.exit("--warmup cannot be negative")
    if a.milestones and formal_labels and a.cache_state == "warm" and a.warmup < 1:
        sys.exit("formal warm startup measurement requires at least one warmup")
    if a.timeout <= 0:
        sys.exit("--timeout must be greater than zero")
    if a.milestones and a.idle_settle < 0:
        sys.exit("--idle-settle cannot be negative")
    if a.evidence and not a.milestones:
        sys.exit("--evidence requires --milestones")
    if a.evidence and a.quiet_evidence is None:
        sys.exit("--evidence requires --quiet-evidence from a passing quiet gate")
    if a.milestones and formal_labels and a.build_evidence is None:
        sys.exit("formal milestone measurement requires --build-evidence for --exe")
    if a.evidence and a.rounds < 10:
        sys.exit("--evidence requires at least 10 rounds")
    if a.evidence and a.label not in EVIDENCE_VARIANT_LABELS:
        sys.exit(
            "--evidence requires --label as one of: "
            + ", ".join(sorted(EVIDENCE_VARIANT_LABELS))
        )
    if a.evidence and a.compare:
        if a.compare_label not in EVIDENCE_VARIANT_LABELS:
            sys.exit(
                "--evidence with --compare requires --compare-label as one of: "
                + ", ".join(sorted(EVIDENCE_VARIANT_LABELS))
            )
        if a.compare_label == a.label:
            sys.exit("startup evidence variant labels must be distinct")
    if a.milestones and formal_labels and a.compare and a.compare_build_evidence is None:
        sys.exit("formal comparison requires --compare-build-evidence")
    if decision_pair and a.threshold_evidence is None:
        sys.exit("full/no-model measurement requires owner-approved --threshold-evidence")
    if a.threshold_evidence is not None and not decision_pair:
        sys.exit("--threshold-evidence is only valid for full/no-model comparison")

    if a.evidence is not None:
        try:
            require_distinct_output_path(
                a.evidence,
                a.exe,
                a.compare,
                a.build_evidence,
                a.compare_build_evidence,
                a.quiet_evidence,
                a.threshold_evidence,
                Path(a.open) if a.open is not None else None,
            )
        except ValueError as error:
            sys.exit(str(error))

    exes = [a.exe] + ([a.compare] if a.compare else [])
    for exe in exes:
        if not exe.is_file():
            sys.exit(f"{exe} not found")

    if a.milestones:
        cmd_startup_milestones(a, exes)
        return

    for _ in range(a.warmup):
        for exe in exes:
            startup_once(exe, a.open, a.timeout)

    if a.compare:
        comparison = measure_abba(
            a.rounds,
            lambda: startup_once(a.exe, a.open, a.timeout),
            lambda: startup_once(a.compare, a.open, a.timeout),
        )
        summarize_startup(f"A {a.exe}", list(comparison.samples_a))
        summarize_startup(f"B {a.compare}", list(comparison.samples_b))
        summarize_startup_comparison(str(a.exe), str(a.compare), comparison)
    else:
        samples = [startup_once(a.exe, a.open, a.timeout) for _ in range(a.rounds)]
        summarize_startup(str(a.exe), samples)


def duration_us(text: str) -> float:
    """Parse Rust's compact `Duration` debug form into microseconds."""
    match = re.search(r"first\s+([0-9.]+)(ns|[µμu]s|ms|s)\s+subsequent", text)
    if not match:
        raise ValueError(f"cannot parse first/subsequent duration from: {text}")
    value = float(match.group(1))
    return value * {
        "ns": 0.001,
        "µs": 1.0,
        "μs": 1.0,
        "us": 1.0,
        "ms": 1000.0,
        "s": 1_000_000.0,
    }[match.group(2)]


def ignored_cost_once(
    exe: Path,
    test_name: str,
    timeout: float,
    *,
    label: str,
    env: dict[str, str] | None = None,
) -> float:
    probe = _probe_module()
    result = probe.subprocess.run(
        [str(exe), test_name, "--ignored", "--nocapture", "--exact"],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        env=env,
    )
    output = result.stdout + result.stderr
    if result.returncode:
        sys.exit(f"{exe} {label} probe failed with {result.returncode}:\n{output}")
    try:
        return duration_us(output)
    except ValueError as error:
        sys.exit(str(error))


def formula_once(exe: Path, font_dir: Path | None, timeout: float) -> float:
    probe = _probe_module()
    env = probe.os.environ.copy()
    env.pop("MT_MATH_FONT_DIR", None)
    if font_dir is not None:
        env["MT_MATH_FONT_DIR"] = str(font_dir)
    return ignored_cost_once(
        exe,
        "first_formula_costs_little_more_than_the_rest",
        timeout,
        label="formula",
        env=env,
    )


def model_first_use_once(exe: Path, timeout: float) -> float:
    return ignored_cost_once(
        exe,
        "first_model_transport_use_cost",
        timeout,
        label="model first-use",
    )


def summarize_formula(label: str, samples: list[float]) -> None:
    print(f"{label}: {len(samples)} samples")
    print("  " + "  ".join(f"{sample:7.1f}" for sample in samples))
    print(
        f"  median {median(samples):.1f} us  "
        f"p95 {nearest_rank_percentile(samples, 0.95):.1f} us"
    )


def summarize_formula_comparison(comparison: AbbaComparison) -> None:
    print(f"paired comparison: B - A ({len(comparison.deltas)} A-B-B-A rounds)")
    for index, (a_value, b_value, delta, percent) in enumerate(
        zip(
            comparison.paired_a,
            comparison.paired_b,
            comparison.deltas,
            comparison.percentages,
            strict=True,
        ),
        start=1,
    ):
        print(
            f"  round {index:>2}: A {a_value:7.1f}  B {b_value:7.1f}  "
            f"B-A {delta:+7.1f} us {percent:+6.2f}%"
        )
    print(
        f"  median paired A {median(comparison.paired_a):.1f} us  "
        f"B {median(comparison.paired_b):.1f} us"
    )
    print(
        f"  median B-A {median(comparison.deltas):+.1f} us  "
        f"{median(comparison.percentages):+.2f}%"
    )


def cmd_formula(a: argparse.Namespace) -> None:
    """First-formula A-B-B-A comparison using prebuilt test executables."""
    if a.rounds < 1:
        sys.exit("--rounds must be at least 1")
    if a.warmup < 0:
        sys.exit("--warmup cannot be negative")
    if a.timeout <= 0:
        sys.exit("--timeout must be greater than zero")
    if a.font_dir is not None and not a.font_dir.is_dir():
        sys.exit(f"{a.font_dir} not found")
    exes = [a.exe] + ([a.compare] if a.compare else [])
    for exe in exes:
        if not exe.is_file():
            sys.exit(f"{exe} not found")

    for _ in range(a.warmup):
        for exe in exes:
            formula_once(exe, a.font_dir, a.timeout)

    if not a.compare:
        samples = [formula_once(a.exe, a.font_dir, a.timeout) for _ in range(a.rounds)]
        summarize_formula(str(a.exe), samples)
        return

    comparison = measure_abba(
        a.rounds,
        lambda: formula_once(a.exe, a.font_dir, a.timeout),
        lambda: formula_once(a.compare, a.font_dir, a.timeout),
    )
    summarize_formula(f"A {a.exe}", list(comparison.samples_a))
    summarize_formula(f"B {a.compare}", list(comparison.samples_b))
    summarize_formula_comparison(comparison)


def cmd_model_first_use(a: argparse.Namespace) -> None:
    probe = _probe_module()
    if a.rounds < 1:
        sys.exit("--rounds must be at least 1")
    if a.warmup < 0:
        sys.exit("--warmup cannot be negative")
    if a.timeout <= 0:
        sys.exit("--timeout must be greater than zero")
    if not a.exe.is_file():
        sys.exit(f"{a.exe} not found")

    if a.evidence is None:
        for _ in range(a.warmup):
            probe.model_first_use_once(a.exe, a.timeout)
        samples = [probe.model_first_use_once(a.exe, a.timeout) for _ in range(a.rounds)]
        summarize_formula(str(a.exe), samples)
        return

    if a.rounds < 10:
        sys.exit("model first-use evidence requires at least 10 rounds")
    if a.quiet_evidence is None:
        sys.exit("model first-use evidence requires --quiet-evidence")
    if a.build_evidence is None:
        sys.exit("model first-use evidence requires --build-evidence")
    if a.app_exe is None or not a.app_exe.is_file():
        sys.exit("model first-use evidence requires an existing --app-exe")
    if a.app_build_evidence is None:
        sys.exit("model first-use evidence requires --app-build-evidence")
    try:
        require_distinct_output_path(
            a.evidence,
            a.exe,
            a.app_exe,
            a.build_evidence,
            a.app_build_evidence,
            a.quiet_evidence,
        )
    except ValueError as error:
        sys.exit(str(error))

    from ..native.runtime import HarnessBlocked, HarnessFailure, sha256_file

    source_snapshot = probe.source_state()
    try:
        host_context = probe.goal04_host_context()
    except HarnessBlocked as error:
        sys.exit(f"model first-use preflight BLOCKED: {error.code}")
    except HarnessFailure as error:
        sys.exit(f"model first-use preflight failed: {error.code}")
    measurement_started_at = datetime.now(UTC)
    try:
        quiet_gate = probe.read_evidence_object(a.quiet_evidence)
        probe.validate_startup_quiet_evidence(
            quiet_gate,
            source=source_snapshot,
            host=host_context,
            checked_at=measurement_started_at,
        )
        quiet_gate = probe.normalized_quiet_evidence(quiet_gate)
        test_build = probe.load_build_evidence(
            a.build_evidence,
            variant_name="model-first-use",
            source=source_snapshot,
            executable=a.exe,
        )
        full_build = probe.load_build_evidence(
            a.app_build_evidence,
            variant_name="full",
            source=source_snapshot,
            executable=a.app_exe,
        )
    except ValueError as error:
        sys.exit(f"model first-use evidence failed: {error}")
    if test_build["toolchain"] != full_build["toolchain"]:
        sys.exit("model first-use build manifests use different Rust toolchains")

    with tempfile.TemporaryDirectory(prefix="markturbo-model-first-use-") as directory:
        executable = Path(directory).resolve() / "model-first-use.exe"
        shutil.copy2(a.exe, executable)
        if sha256_file(executable).evidence() != test_build["executable"]:
            sys.exit("model first-use executable changed while creating its private copy")
        for _ in range(a.warmup):
            probe.model_first_use_once(executable, a.timeout)
        samples = [
            probe.model_first_use_once(executable, a.timeout) for _ in range(a.rounds)
        ]
        summarize_formula("model-first-use", samples)
        if sha256_file(executable).evidence() != test_build["executable"]:
            sys.exit("model first-use executable changed during measurement")

    if probe.source_state() != source_snapshot:
        sys.exit("source state changed during model first-use measurement")
    if sha256_file(a.app_exe).evidence() != full_build["executable"]:
        sys.exit("full application executable changed during model first-use measurement")
    probe.write_model_first_use_evidence(
        a.evidence,
        measurement_started_at=measurement_started_at,
        source=source_snapshot,
        host=host_context,
        quiet_gate=quiet_gate,
        full_build=full_build,
        test_build=test_build,
        samples=samples,
        rounds=a.rounds,
        warmup=a.warmup,
    )
