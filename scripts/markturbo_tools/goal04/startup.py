"""Goal 04 startup trace parsing, quiet gate, and startup/first-use evidence."""

from __future__ import annotations

import json
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path
from statistics import median

from ..metrics import inclusive_p95, nearest_rank_percentile, summarize_abba_samples
from .build import canonical_build_evidence
from .common import (
    EVIDENCE_VARIANT_LABELS,
    MODEL_FIRST_USE_EVIDENCE_SCHEMA,
    QUIET_EVIDENCE_MAX_AGE,
    STARTUP_COMPARISON_FIELDS,
    STARTUP_EVIDENCE_SCHEMA,
    STARTUP_IDLE_FIELDS,
    STARTUP_MILESTONE_FIELDS,
    STARTUP_QUIET_SCHEMA,
    STARTUP_TRACE_EVENTS,
    STARTUP_TRACE_SCHEMA,
    StartupSample,
    StartupTraceEvent,
    finite_number,
    is_exact_int,
    parse_evidence_time,
    safe_command,
    validate_fingerprint,
    validate_goal04_host_context,
    validate_safe_command_list,
    validate_source_state,
)
from .decision import canonical_threshold_evidence, evaluate_model_threshold


def _active_rust_target() -> str:
    pkg = sys.modules.get(__package__ or "")
    return pkg.rust_target() if pkg is not None else "unknown"


def parse_startup_trace(
    text: str,
    *,
    nonce: str,
    pid: int,
    frequency: int,
) -> dict[str, StartupTraceEvent]:
    """Parse the app's content-free startup trace, rejecting mixed runs."""
    events: dict[str, StartupTraceEvent] = {}
    for line_number, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise ValueError(f"invalid startup trace JSON on line {line_number}") from error
        if not isinstance(row, dict) or row.get("schema") != STARTUP_TRACE_SCHEMA:
            raise ValueError(f"invalid startup trace schema on line {line_number}")
        if row.get("nonce") != nonce:
            raise ValueError(f"startup trace nonce mismatch on line {line_number}")
        if row.get("pid") != pid:
            raise ValueError(f"startup trace pid mismatch on line {line_number}")
        if row.get("frequency") != frequency:
            raise ValueError(f"startup trace frequency mismatch on line {line_number}")
        name = row.get("event")
        if name not in STARTUP_TRACE_EVENTS:
            raise ValueError(f"unknown startup event on line {line_number}: {name!r}")
        if name in events:
            raise ValueError(f"duplicate startup event: {name}")
        counter = row.get("counter")
        detail = row.get("detail")
        if not isinstance(counter, int) or counter < 0:
            raise ValueError(f"invalid startup counter on line {line_number}")
        if detail is not None and not isinstance(detail, str):
            raise ValueError(f"invalid startup event detail on line {line_number}")
        events[name] = StartupTraceEvent(counter, frequency, detail)
    return events


class StartupTraceReader:
    """Incrementally read complete trace rows without perturbing every poll."""

    def __init__(self, path: Path, *, nonce: str, pid: int, frequency: int) -> None:
        self.path = path
        self.nonce = nonce
        self.pid = pid
        self.frequency = frequency
        self.stream = None
        self.partial = ""
        self.events: dict[str, StartupTraceEvent] = {}

    def read(self) -> dict[str, StartupTraceEvent]:
        if self.stream is None:
            try:
                self.stream = self.path.open("r", encoding="utf-8", errors="strict", newline="")
            except FileNotFoundError:
                return dict(self.events)
        chunk = self.stream.read()
        if not chunk:
            return dict(self.events)
        lines = (self.partial + chunk).splitlines(keepends=True)
        self.partial = ""
        if lines and not lines[-1].endswith("\n"):
            self.partial = lines.pop()
        if lines:
            parsed = parse_startup_trace(
                "".join(lines),
                nonce=self.nonce,
                pid=self.pid,
                frequency=self.frequency,
            )
            duplicate = self.events.keys() & parsed.keys()
            if duplicate:
                raise ValueError(f"duplicate startup event: {min(duplicate)}")
            self.events.update(parsed)
        return dict(self.events)

    def close(self) -> None:
        if self.stream is not None:
            self.stream.close()
            self.stream = None


def trace_milestones(
    events: dict[str, StartupTraceEvent],
    *,
    start_counter: int,
    frequency: int,
) -> dict[str, float]:
    """Convert a complete ordered trace to milliseconds from harness launch."""
    missing = [name for name in STARTUP_TRACE_EVENTS if name not in events]
    if missing:
        raise ValueError(f"missing startup event(s): {', '.join(missing)}")
    counters = [events[name].counter for name in STARTUP_TRACE_EVENTS]
    if counters != sorted(counters):
        raise ValueError("startup event order is invalid")
    if counters[0] < start_counter:
        raise ValueError("startup event precedes the harness launch counter")
    return {
        f"{name}_ms": (events[name].counter - start_counter) / frequency * 1000
        for name in STARTUP_TRACE_EVENTS
    }


def quiet_gate_failures(
    cpu: list[float],
    disk: list[float],
    max_cpu_median: float,
    max_cpu_p95: float,
    max_disk_median: float,
    max_disk_p95: float,
) -> list[str]:
    checks = [
        ("CPU median", median(cpu), max_cpu_median),
        ("CPU p95", nearest_rank_percentile(cpu, 0.95), max_cpu_p95),
        ("disk median", median(disk), max_disk_median),
        ("disk p95", nearest_rank_percentile(disk, 0.95), max_disk_p95),
    ]
    return [
        f"{name} {value:.2f}% > {limit:.2f}%"
        for name, value, limit in checks
        if value > limit
    ]


def summarize_startup_milestones(label: str, samples: tuple[StartupSample, ...]) -> None:
    print(f"{label}: {len(samples)} milestone samples")
    for index, sample in enumerate(samples, start=1):
        print(f"  sample {index:>2}: {json.dumps(sample.evidence(), sort_keys=True)}")
    for field in STARTUP_MILESTONE_FIELDS:
        values = [float(getattr(sample, field)) for sample in samples]
        p95 = values[0] if len(values) == 1 else inclusive_p95(values)
        print(
            f"  {field.removesuffix('_ms'):<27} median {median(values):7.1f} ms  "
            f"p95 {p95:7.1f} ms"
        )
    for field in STARTUP_IDLE_FIELDS:
        values = [float(getattr(sample, field)) for sample in samples]
        unit = "MB" if field.endswith("_mb") else ""
        p95 = values[0] if len(values) == 1 else inclusive_p95(values)
        print(
            f"  {field:<27} median {median(values):7.1f} {unit:<2}  "
            f"p95 {p95:7.1f} {unit}"
        )


def milestone_comparison(
    samples_a: tuple[StartupSample, ...],
    samples_b: tuple[StartupSample, ...],
) -> dict[str, dict[str, object]]:
    """Summarize structured A-B-B-A pairs for every named milestone."""
    if len(samples_a) != len(samples_b) or len(samples_a) % 2:
        raise ValueError("startup A-B-B-A samples must have matching even lengths")
    result: dict[str, dict[str, object]] = {}
    for field in STARTUP_COMPARISON_FIELDS:
        values_a = [float(getattr(sample, field)) for sample in samples_a]
        values_b = [float(getattr(sample, field)) for sample in samples_b]
        comparison = summarize_abba_samples(
            tuple(values_a), tuple(values_b), lambda pair: sum(pair) / 2
        )
        result[field] = {
            "paired_a": list(comparison.paired_a),
            "paired_b": list(comparison.paired_b),
            "b_minus_a": list(comparison.deltas),
            "b_minus_a_percent": list(comparison.percentages),
            "median_b_minus_a": median(comparison.deltas),
            "median_b_minus_a_percent": median(comparison.percentages),
        }
    return result


def startup_summary(samples: tuple[StartupSample, ...]) -> dict[str, dict[str, float]]:
    result: dict[str, dict[str, float]] = {}
    for field in STARTUP_COMPARISON_FIELDS:
        values = [float(getattr(sample, field)) for sample in samples]
        result[field] = {
            "median": median(values),
            "p95": inclusive_p95(values),
        }
    return result


def startup_sample_from_evidence(value: object) -> StartupSample:
    expected_keys = {
        *STARTUP_MILESTONE_FIELDS,
        "initial_state",
        *STARTUP_IDLE_FIELDS,
    }
    if not isinstance(value, dict) or set(value) != expected_keys:
        raise ValueError("startup evidence contains an invalid sample shape")
    for field in STARTUP_MILESTONE_FIELDS + (
        "idle_working_set_mb",
        "idle_private_mb",
        "peak_working_set_mb",
    ):
        if not finite_number(value[field]) or value[field] <= 0:
            raise ValueError("startup evidence contains an invalid sample value")
    for field in ("page_faults", "threads"):
        if not is_exact_int(value[field]) or value[field] < 0:
            raise ValueError("startup evidence contains an invalid sample value")
    if value["threads"] == 0 or value["peak_working_set_mb"] < value["idle_working_set_mb"]:
        raise ValueError("startup evidence contains an invalid idle sample")
    if value["initial_state"] not in {"welcome", "workspace", "bare"}:
        raise ValueError("startup evidence contains an invalid initial state")
    ordered = [
        value["process_started_ms"],
        value["initial_state_ready_ms"],
        value["first_frame_painted_ms"],
        value["first_input_handled_ms"],
    ]
    if ordered != sorted(ordered):
        raise ValueError("startup evidence milestone order is invalid")
    return StartupSample(**value)


def validate_quiet_evidence(evidence: dict[str, object]) -> None:
    if evidence.get("schema") != STARTUP_QUIET_SCHEMA:
        raise ValueError("invalid Goal 04 quiet evidence schema")
    if evidence.get("status") not in {"PASS", "FAIL"}:
        raise ValueError("invalid Goal 04 quiet evidence status")
    parse_evidence_time(evidence.get("created_at"), "quiet evidence created_at")
    validate_source_state(evidence.get("source"))
    validate_goal04_host_context(evidence.get("host"))
    window = evidence.get("window")
    thresholds = evidence.get("thresholds")
    samples = evidence.get("samples")
    if (
        not isinstance(window, dict)
        or not isinstance(thresholds, dict)
        or not isinstance(samples, dict)
    ):
        raise ValueError("quiet evidence is missing its sample window")
    expected = window.get("samples")
    interval = window.get("interval_seconds")
    waited = evidence.get("waited_seconds")
    cpu = samples.get("cpu_percent")
    disk = samples.get("disk_percent")
    if (
        not isinstance(expected, int)
        or expected < 2
        or not finite_number(interval)
        or interval <= 0
        or not finite_number(waited)
        or waited < 0
        or not isinstance(cpu, list)
        or not isinstance(disk, list)
        or len(cpu) != expected
        or len(disk) != expected
        or not all(finite_number(value) and 0 <= value <= 100 for value in cpu + disk)
    ):
        raise ValueError("quiet evidence sample counts do not match")
    threshold_names = (
        "max_cpu_median_percent",
        "max_cpu_p95_percent",
        "max_disk_median_percent",
        "max_disk_p95_percent",
    )
    if not all(
        finite_number(thresholds.get(name)) and thresholds[name] >= 0
        for name in threshold_names
    ):
        raise ValueError("quiet evidence thresholds are invalid")
    failures = quiet_gate_failures(
        cpu,
        disk,
        thresholds["max_cpu_median_percent"],
        thresholds["max_cpu_p95_percent"],
        thresholds["max_disk_median_percent"],
        thresholds["max_disk_p95_percent"],
    )
    expected_status = "FAIL" if failures else "PASS"
    if evidence.get("status") != expected_status:
        raise ValueError("quiet evidence status does not match its samples")


def normalized_quiet_evidence(evidence: dict[str, object]) -> dict[str, object]:
    """Keep only content-free fields and recompute all derived quiet results."""
    validate_quiet_evidence(evidence)
    window = evidence["window"]
    thresholds = evidence["thresholds"]
    samples = evidence["samples"]
    assert isinstance(window, dict)
    assert isinstance(thresholds, dict)
    assert isinstance(samples, dict)
    cpu = list(samples["cpu_percent"])
    disk = list(samples["disk_percent"])
    failures = quiet_gate_failures(
        cpu,
        disk,
        thresholds["max_cpu_median_percent"],
        thresholds["max_cpu_p95_percent"],
        thresholds["max_disk_median_percent"],
        thresholds["max_disk_p95_percent"],
    )
    return {
        "schema": STARTUP_QUIET_SCHEMA,
        "created_at": evidence["created_at"],
        "status": "FAIL" if failures else "PASS",
        "source": evidence["source"],
        "host": evidence["host"],
        "window": {
            "samples": window["samples"],
            "interval_seconds": window["interval_seconds"],
        },
        "waited_seconds": evidence["waited_seconds"],
        "thresholds": {
            name: thresholds[name]
            for name in (
                "max_cpu_median_percent",
                "max_cpu_p95_percent",
                "max_disk_median_percent",
                "max_disk_p95_percent",
            )
        },
        "samples": {"cpu_percent": cpu, "disk_percent": disk},
        "summary": {
            "cpu_median_percent": median(cpu),
            "cpu_p95_percent": nearest_rank_percentile(cpu, 0.95),
            "disk_median_percent": median(disk),
            "disk_p95_percent": nearest_rank_percentile(disk, 0.95),
        },
        "failures": failures,
    }


def validate_startup_quiet_evidence(
    evidence: dict[str, object],
    *,
    source: dict[str, object],
    host: dict[str, object],
    checked_at: datetime,
) -> None:
    validate_quiet_evidence(evidence)
    if evidence.get("status") != "PASS":
        raise ValueError("startup measurement requires a passing quiet gate")
    if evidence.get("source") != source:
        raise ValueError("quiet evidence was captured from a different source state")
    if evidence.get("host") != host:
        raise ValueError("quiet evidence was captured from a different host or session")
    age = checked_at.astimezone(UTC) - parse_evidence_time(
        evidence.get("created_at"), "quiet evidence created_at"
    )
    if age < timedelta(0) or age > QUIET_EVIDENCE_MAX_AGE:
        raise ValueError("quiet evidence is stale; capture a new gate immediately before startup")


def validate_startup_evidence(evidence: dict[str, object]) -> None:
    if evidence.get("schema") != STARTUP_EVIDENCE_SCHEMA:
        raise ValueError("invalid Goal 04 startup evidence schema")
    created_at = parse_evidence_time(evidence.get("created_at"), "created_at")
    source = evidence.get("source")
    validate_source_state(source)
    assert isinstance(source, dict)
    host = evidence.get("host")
    validate_goal04_host_context(host)
    assert isinstance(host, dict)
    checked_at = parse_evidence_time(
        evidence.get("measurement_started_at"), "measurement_started_at"
    )
    if created_at < checked_at:
        raise ValueError("startup evidence predates its measurement")
    quiet = evidence.get("quiet_gate")
    if not isinstance(quiet, dict):
        raise ValueError("startup evidence requires a passing quiet gate")
    validate_startup_quiet_evidence(quiet, source=source, host=host, checked_at=checked_at)
    if normalized_quiet_evidence(quiet) != quiet:
        raise ValueError("startup quiet evidence is not canonical")
    rounds = evidence.get("rounds")
    if not isinstance(rounds, int) or rounds < 10:
        raise ValueError("startup evidence requires at least 10 rounds")
    cache_state = evidence.get("cache_state")
    warmup = evidence.get("warmup_launches_per_variant")
    idle_settle = evidence.get("idle_settle_seconds")
    if (
        not is_exact_int(warmup)
        or warmup < 0
        or (cache_state == "warm" and warmup < 1)
        or not finite_number(idle_settle)
        or idle_settle < 0
    ):
        raise ValueError("startup evidence measurement controls are invalid")
    if (
        not isinstance(cache_state, str)
        or cache_state not in {"warm", "fresh-profile"}
        or evidence.get("cache_control")
        != {
            "data_and_config_roots": (
                "reused per variant across warmup and measured launches"
                if cache_state == "warm"
                else "fresh isolated roots for every launch"
            ),
            "windows_file_cache": "not flushed",
            "cold_start_claim": False,
        }
    ):
        raise ValueError("startup evidence cache contract is invalid")
    if evidence.get("target") != _active_rust_target() or evidence.get("profile") != "release":
        raise ValueError("startup evidence target or profile does not match")
    validate_safe_command_list(
        evidence.get("command"), "startup evidence command is not content-free"
    )
    if evidence.get("instrumentation") != {
        "schema": STARTUP_TRACE_SCHEMA,
        "input": "Win32 SendInput VK_F24 -> GPUI action acknowledgement",
        "first_frame": (
            "GPUI post-render callback for the first application frame; "
            "not a DWM presentation timestamp"
        ),
        "comparison_scope": "enabled identically for every compared variant",
    }:
        raise ValueError("startup evidence instrumentation contract is invalid")
    variants = evidence.get("variants")
    if not isinstance(variants, list) or not variants:
        raise ValueError("startup evidence requires at least one variant")
    comparison = evidence.get("comparison")
    if len(variants) not in {1, 2} or (len(variants) == 2) != isinstance(comparison, dict):
        raise ValueError("startup evidence comparison shape is invalid")
    expected_samples = rounds * (2 if len(variants) == 2 else 1)
    labels = [variant.get("label") for variant in variants if isinstance(variant, dict)]
    if (
        len(labels) != len(variants)
        or len(set(labels)) != len(labels)
        or any(label not in EVIDENCE_VARIANT_LABELS for label in labels)
    ):
        raise ValueError("startup evidence requires distinct variant labels")
    decision_pair = labels == ["full", "no-model"]
    if "no-model" in labels and not decision_pair:
        raise ValueError("no-model startup evidence requires the full/no-model decision pair")
    if evidence.get("decision_scope") != ("model-transport" if decision_pair else "diagnostic"):
        raise ValueError("startup evidence decision scope is invalid")
    threshold = evidence.get("threshold")
    if decision_pair:
        if not isinstance(threshold, dict) or set(threshold) != {"artifact", "record"}:
            raise ValueError("model-transport evidence requires an approved threshold")
        validate_fingerprint(threshold.get("artifact"), "threshold artifact")
        record = threshold.get("record")
        if not isinstance(record, dict) or canonical_threshold_evidence(record) != record:
            raise ValueError("startup threshold record is invalid")
        if (
            record.get("source") != source
            or parse_evidence_time(record.get("created_at"), "threshold evidence created_at")
            > checked_at
        ):
            raise ValueError("startup threshold record is not pre-registered")
    elif threshold is not None:
        raise ValueError("diagnostic startup evidence cannot carry a decision threshold")
    preflight = evidence.get("preflight")
    if not isinstance(preflight, dict) or set(preflight) != set(labels):
        raise ValueError("startup evidence preflight map is invalid")
    parsed_samples: list[tuple[StartupSample, ...]] = []
    builds: list[dict[str, object]] = []
    for variant in variants:
        assert isinstance(variant, dict)
        label = variant["label"]
        executable = variant.get("executable")
        build = variant.get("build")
        samples = variant.get("samples")
        if (
            not isinstance(executable, dict)
            or not isinstance(executable.get("byte_count"), int)
            or not isinstance(executable.get("sha256"), str)
            or not isinstance(samples, list)
            or len(samples) != expected_samples
        ):
            raise ValueError("startup evidence contains an invalid variant")
        fingerprint = {
            "byte_count": executable.get("byte_count"),
            "sha256": executable.get("sha256"),
        }
        validate_fingerprint(fingerprint)
        if not isinstance(build, dict) or canonical_build_evidence(build) != build:
            raise ValueError("startup evidence contains invalid build provenance")
        if (
            build.get("variant") != label
            or build.get("artifact_kind") != "application"
            or build.get("source") != source
            or build.get("executable") != fingerprint
        ):
            raise ValueError("startup build provenance does not match the variant")
        builds.append(build)
        preflight_entry = preflight.get(label)
        if not isinstance(preflight_entry, dict):
            raise ValueError("startup evidence preflight entry is invalid")
        preflight_executable = preflight_entry.get("executable")
        if (
            not isinstance(preflight_executable, dict)
            or preflight_executable.get("byte_count") != executable.get("byte_count")
            or preflight_executable.get("sha256") != executable.get("sha256")
            or preflight_executable.get("format") != "PE32+"
            or preflight_executable.get("machine") != "x86_64"
            or preflight_executable.get("hash_verified") is not True
            or preflight_entry.get("environment") != host.get("environment")
        ):
            raise ValueError("startup evidence preflight does not match the variant")
        parsed = tuple(startup_sample_from_evidence(sample) for sample in samples)
        if label == "bare":
            if any(sample.initial_state != "bare" for sample in parsed):
                raise ValueError("bare startup evidence has the wrong initial state")
        elif any(sample.initial_state == "bare" for sample in parsed):
            raise ValueError("application startup evidence has a bare initial state")
        if variant.get("summary") != startup_summary(parsed):
            raise ValueError("startup evidence summary does not match its samples")
        parsed_samples.append(parsed)
    if len(builds) == 2 and builds[0].get("toolchain") != builds[1].get("toolchain"):
        raise ValueError("startup comparison builds use different Rust toolchains")
    if len(parsed_samples) == 2 and comparison != milestone_comparison(
        parsed_samples[0], parsed_samples[1]
    ):
        raise ValueError("startup evidence comparison does not match its samples")
    expected_evaluation = (
        evaluate_model_threshold(parsed_samples[0], parsed_samples[1], threshold)  # type: ignore[arg-type]
        if decision_pair
        else None
    )
    if evidence.get("threshold_evaluation") != expected_evaluation:
        raise ValueError("startup threshold evaluation does not match its samples")


def write_startup_evidence(
    path: Path,
    *,
    label_a: str,
    samples_a: tuple[StartupSample, ...],
    cache_state: str,
    rounds: int,
    warmup: int,
    idle_settle: float,
    measurement_started_at: datetime,
    source: dict[str, object],
    host: dict[str, object],
    build_a: dict[str, object],
    preflight_a: dict[str, object],
    quiet_gate: dict[str, object],
    threshold: dict[str, object] | None = None,
    label_b: str | None = None,
    samples_b: tuple[StartupSample, ...] = (),
    build_b: dict[str, object] | None = None,
    preflight_b: dict[str, object] | None = None,
) -> None:
    def variant(
        label: str,
        samples: tuple[StartupSample, ...],
        build: dict[str, object],
        preflight: dict[str, object],
    ) -> dict[str, object]:
        executable = preflight.get("executable")
        if not isinstance(executable, dict):
            raise ValueError("preflight did not record executable evidence")
        return {
            "label": label,
            "executable": dict(executable),
            "build": build,
            "samples": [sample.evidence() for sample in samples],
            "summary": startup_summary(samples),
        }

    preflight_map: dict[str, object] = {label_a: preflight_a}
    variants_list: list[dict[str, object]] = [
        variant(label_a, samples_a, build_a, preflight_a)
    ]
    evidence: dict[str, object] = {
        "schema": STARTUP_EVIDENCE_SCHEMA,
        "created_at": datetime.now(UTC).isoformat(),
        "measurement_started_at": measurement_started_at.isoformat(),
        "command": safe_command(),
        "source": source,
        "target": _active_rust_target(),
        "profile": "release",
        "host": host,
        "cache_state": cache_state,
        "cache_control": {
            "data_and_config_roots": (
                "reused per variant across warmup and measured launches"
                if cache_state == "warm"
                else "fresh isolated roots for every launch"
            ),
            "windows_file_cache": "not flushed",
            "cold_start_claim": False,
        },
        "rounds": rounds,
        "warmup_launches_per_variant": warmup,
        "idle_settle_seconds": idle_settle,
        "instrumentation": {
            "schema": STARTUP_TRACE_SCHEMA,
            "input": "Win32 SendInput VK_F24 -> GPUI action acknowledgement",
            "first_frame": (
                "GPUI post-render callback for the first application frame; "
                "not a DWM presentation timestamp"
            ),
            "comparison_scope": "enabled identically for every compared variant",
        },
        "decision_scope": (
            "model-transport" if [label_a, label_b] == ["full", "no-model"] else "diagnostic"
        ),
        "threshold": threshold,
        "threshold_evaluation": None,
        "quiet_gate": quiet_gate,
        "preflight": preflight_map,
        "variants": variants_list,
    }
    if label_b is not None and build_b is not None and preflight_b is not None:
        preflight_map[label_b] = preflight_b
        variants_list.append(variant(label_b, samples_b, build_b, preflight_b))
        evidence["comparison"] = milestone_comparison(samples_a, samples_b)
        if [label_a, label_b] == ["full", "no-model"]:
            assert threshold is not None
            evidence["threshold_evaluation"] = evaluate_model_threshold(
                samples_a,
                samples_b,
                threshold,
            )
    from ..native.runtime import write_evidence

    write_evidence(path, evidence, validate_startup_evidence)


def model_first_use_cache_state(warmup: int) -> dict[str, str]:
    return {
        "process": "fresh process per sample",
        "transport": "cold initialization inside each process",
        "windows_file_cache": (
            f"warmed by {warmup} discarded process run(s); not flushed"
            if warmup
            else "not warmed by the harness; not flushed"
        ),
    }


def validate_model_first_use_evidence(evidence: dict[str, object]) -> None:
    if evidence.get("schema") != MODEL_FIRST_USE_EVIDENCE_SCHEMA:
        raise ValueError("invalid Goal 04 model first-use evidence schema")
    created_at = parse_evidence_time(evidence.get("created_at"), "created_at")
    checked_at = parse_evidence_time(
        evidence.get("measurement_started_at"), "measurement_started_at"
    )
    if created_at < checked_at:
        raise ValueError("model first-use evidence predates its measurement")
    source = evidence.get("source")
    validate_source_state(source)
    assert isinstance(source, dict)
    host = evidence.get("host")
    validate_goal04_host_context(host)
    assert isinstance(host, dict)
    quiet = evidence.get("quiet_gate")
    if not isinstance(quiet, dict):
        raise ValueError("model first-use evidence requires a passing quiet gate")
    validate_startup_quiet_evidence(quiet, source=source, host=host, checked_at=checked_at)
    if normalized_quiet_evidence(quiet) != quiet:
        raise ValueError("model first-use quiet evidence is not canonical")
    rounds = evidence.get("rounds")
    warmup = evidence.get("warmup_runs")
    samples = evidence.get("samples_us")
    if (
        not is_exact_int(rounds)
        or rounds < 10
        or not is_exact_int(warmup)
        or warmup < 0
        or not isinstance(samples, list)
        or len(samples) != rounds
        or not all(finite_number(value) and value >= 0 for value in samples)
    ):
        raise ValueError("model first-use samples are invalid")
    expected_summary = {
        "median_us": median(samples),
        "p95_us": nearest_rank_percentile(samples, 0.95),
    }
    if evidence.get("summary") != expected_summary:
        raise ValueError("model first-use summary does not match its samples")
    if evidence.get("cache_state") != model_first_use_cache_state(warmup):
        raise ValueError("model first-use cache state does not match its runs")
    full_build = evidence.get("full_application_build")
    test_build = evidence.get("test_build")
    if (
        not isinstance(full_build, dict)
        or canonical_build_evidence(full_build) != full_build
        or full_build.get("variant") != "full"
        or full_build.get("source") != source
        or not isinstance(test_build, dict)
        or canonical_build_evidence(test_build) != test_build
        or test_build.get("variant") != "model-first-use"
        or test_build.get("source") != source
        or full_build.get("cargo_lock") != test_build.get("cargo_lock")
        or full_build.get("target") != test_build.get("target")
        or full_build.get("profile") != test_build.get("profile")
        or full_build.get("toolchain") != test_build.get("toolchain")
    ):
        raise ValueError("model first-use build provenance is invalid")
    validate_fingerprint(evidence.get("executable"))
    if evidence.get("executable") != test_build.get("executable"):
        raise ValueError("model first-use executable does not match its build")
    if (
        evidence.get("target") != test_build.get("target")
        or evidence.get("profile") != test_build.get("profile")
    ):
        raise ValueError("model first-use target or profile does not match")
    validate_safe_command_list(
        evidence.get("command"), "model first-use command is not content-free"
    )
    if evidence.get("measurement") != {
        "protocol": "first transport initialization plus first loopback HTTP request",
        "subsequent_request": "executed only to preserve the test contract; not reported",
        "ablated_result": "not applicable; model transport is absent",
    }:
        raise ValueError("model first-use measurement contract is invalid")


def write_model_first_use_evidence(
    path: Path,
    *,
    measurement_started_at: datetime,
    source: dict[str, object],
    host: dict[str, object],
    quiet_gate: dict[str, object],
    full_build: dict[str, object],
    test_build: dict[str, object],
    samples: list[float],
    rounds: int,
    warmup: int,
) -> None:
    from ..native.runtime import write_evidence

    evidence: dict[str, object] = {
        "schema": MODEL_FIRST_USE_EVIDENCE_SCHEMA,
        "created_at": datetime.now(UTC).isoformat(),
        "measurement_started_at": measurement_started_at.isoformat(),
        "command": safe_command(),
        "source": source,
        "host": host,
        "target": test_build["target"],
        "profile": test_build["profile"],
        "rounds": rounds,
        "warmup_runs": warmup,
        "cache_state": model_first_use_cache_state(warmup),
        "quiet_gate": quiet_gate,
        "full_application_build": full_build,
        "test_build": test_build,
        "executable": test_build["executable"],
        "samples_us": samples,
        "summary": {
            "median_us": median(samples),
            "p95_us": nearest_rank_percentile(samples, 0.95),
        },
        "measurement": {
            "protocol": "first transport initialization plus first loopback HTTP request",
            "subsequent_request": "executed only to preserve the test contract; not reported",
            "ablated_result": "not applicable; model transport is absent",
        },
    }
    write_evidence(path, evidence, validate_model_first_use_evidence)
