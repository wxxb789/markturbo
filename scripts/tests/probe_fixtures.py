"""Shared synthetic fixtures for probe and Goal 04 evidence contract tests."""

from __future__ import annotations

import copy
import json
import tempfile
from collections.abc import Iterator
from contextlib import contextmanager
from datetime import UTC, datetime, timedelta
from pathlib import Path
from unittest import mock

from scripts.markturbo_tools import goal04, metrics, probe


def fixture_source_state(*, dirty: bool = False) -> dict[str, object]:
    return {
        "revision": "a" * 40,
        "dirty": dirty,
        "worktree_sha256": ("b" * 64) if dirty else None,
    }


def fixture_host_context(*, active_console_session_id: int = 1) -> dict[str, object]:
    return {
        "environment": {
            "platform": "Windows 11",
            "windows_major": 10,
            "windows_minor": 0,
            "windows_build": 22621,
            "architecture": "x86_64",
            "native_machine_code": 34404,
            "python_pointer_bits": 64,
            "wts_state": "WTSActive",
            "active_console_session_id": active_console_session_id,
            "harness_is_console_session": True,
            "input_desktop": "Default",
            "thread_desktop": "Default",
            "harness_process": {
                "session_id": 1,
                "integrity_rid": 8192,
                "integrity": "medium",
            },
        },
        "hardware": {
            "processor": "Test CPU",
            "logical_processors": 8,
            "gpu": ["Test GPU"],
        },
    }


def fixture_fingerprint(seed: int) -> dict[str, object]:
    return {"byte_count": 1000 + seed, "sha256": f"{seed:064x}"}


def fixture_quiet_evidence(
    *,
    created_at: str | None = None,
    status: str | None = None,
    source: dict[str, object] | None = None,
    host: dict[str, object] | None = None,
    cpu: list[float] | None = None,
    disk: list[float] | None = None,
) -> dict[str, object]:
    cpu_values = list(cpu or [1.0, 2.0, 3.0])
    disk_values = list(disk or [0.1, 0.2, 0.3])
    thresholds = {
        "max_cpu_median_percent": 5.0,
        "max_cpu_p95_percent": 10.0,
        "max_disk_median_percent": 2.0,
        "max_disk_p95_percent": 10.0,
    }
    failures = probe.quiet_gate_failures(
        cpu_values,
        disk_values,
        thresholds["max_cpu_median_percent"],
        thresholds["max_cpu_p95_percent"],
        thresholds["max_disk_median_percent"],
        thresholds["max_disk_p95_percent"],
    )
    return {
        "schema": probe.STARTUP_QUIET_SCHEMA,
        "created_at": created_at or datetime(2026, 9, 2, 11, 59, tzinfo=UTC).isoformat(),
        "status": status or ("FAIL" if failures else "PASS"),
        "source": copy.deepcopy(source or fixture_source_state()),
        "host": copy.deepcopy(host or fixture_host_context()),
        "window": {"samples": len(cpu_values), "interval_seconds": 1.0},
        "waited_seconds": float(len(cpu_values)),
        "thresholds": thresholds,
        "samples": {"cpu_percent": cpu_values, "disk_percent": disk_values},
        "summary": {
            "cpu_median_percent": probe.median(cpu_values),
            "cpu_p95_percent": metrics.nearest_rank_percentile(cpu_values, 0.95),
            "disk_median_percent": probe.median(disk_values),
            "disk_p95_percent": metrics.nearest_rank_percentile(disk_values, 0.95),
        },
        "failures": failures,
    }


def fixture_build_evidence(
    variant_name: str,
    *,
    source: dict[str, object] | None = None,
    executable: dict[str, object] | None = None,
    created_at: str | None = None,
) -> dict[str, object]:
    variant = probe.GOAL04_BUILD_VARIANTS[variant_name]
    packages = (
        ["genai", "mt-app", "reqwest", "rustls", "tokio"]
        if variant_name == "full"
        else (
            ["gpui", "mt-app", "serde", "tokio"]
            if variant_name == "no-model"
            else ["gpui"]
        )
    )
    selected_features = {
        name: (
            ["default"]
            if name != "tokio"
            else (
                ["net", "rt-multi-thread", "time"]
                if variant_name == "full"
                else ["rt", "time"]
            )
        )
        for name in packages
        if name in {"genai", "reqwest", "rustls", "tokio", "hyper", "tokio-rustls"}
    }
    executable_value = copy.deepcopy(
        executable or fixture_fingerprint(100 + len(variant_name))
    )
    cargo_bloat = None
    if variant_name in {"full", "no-model"}:
        cargo_bloat = {
            "version": "cargo-bloat 0.12.1",
            "command": probe.goal04_bloat_command(variant),
            "file_size": executable_value["byte_count"],
            "text_section_size": min(65432, executable_value["byte_count"]),
            "crates": (
                [
                    {"name": "genai", "size": 6000},
                    {"name": "reqwest", "size": 5000},
                    {"name": "rustls?", "size": 4000},
                ]
                if variant_name == "full"
                else [{"name": "mt-app", "size": 1234}]
            ),
        }
    return {
        "schema": probe.STARTUP_BUILD_SCHEMA,
        "created_at": created_at or datetime(2026, 9, 2, 11, 0, tzinfo=UTC).isoformat(),
        "variant": variant_name,
        "role": variant.role,
        "artifact_kind": variant.artifact_kind,
        "target_name": variant.target_name,
        "source": copy.deepcopy(source or fixture_source_state()),
        "cargo_lock": fixture_fingerprint(900),
        "target": probe.GOAL04_TARGET,
        "profile": probe.goal04_release_profile(variant),
        "toolchain": {
            "cargo": {
                "command": ["cargo", "-Vv"],
                "release": "1.90.0",
                "commit_hash": "1" * 40,
                "commit_date": "2026-08-01",
                "host": probe.GOAL04_TARGET,
            },
            "rustc": {
                "command": ["rustc", "-vV"],
                "release": "1.90.0",
                "commit_hash": "2" * 40,
                "commit_date": "2026-08-01",
                "host": probe.GOAL04_TARGET,
                "llvm_version": "22.1.0",
            },
            "cargo_config": {"cargo_home_overridden": False, "files": []},
        },
        "features": {
            "default_features": not variant.no_default_features,
            "model_transport": variant.model_transport,
        },
        "behavior": probe.goal04_behavior(variant_name),
        "behavior_verification": (
            {
                "command": probe.goal04_behavior_verification_command(variant_name),
                "passed": 1,
                "failed": 0,
            }
            if variant_name == "no-model"
            else None
        ),
        "platform_setup": probe.goal04_platform_setup(variant),
        "build": {
            "command": probe.goal04_build_command(variant),
            "environment": {
                "CARGO_TARGET_DIR": "<redacted-path>",
                "CARGO_INCREMENTAL": "0",
                "CARGO_PROFILE_RELEASE_OPT_LEVEL": (
                    variant.opt_level if variant_name in {"opt-3", "opt-s"} else None
                ),
            },
        },
        "dependency_graph": {
            "command": probe.goal04_tree_command(variant),
            "packages": packages,
            "selected_features": selected_features,
            "tokio_disposition": probe.goal04_tokio_disposition(variant_name),
        },
        "cargo_bloat": cargo_bloat,
        "executable": executable_value,
        "pe_sections": [
            {
                "name": ".text",
                "virtual_size": 4096,
                "raw_size": 4096,
                "characteristics": 1610612768,
            }
        ],
    }


def fixture_threshold_evidence(
    *,
    created_at: str | None = None,
    source: dict[str, object] | None = None,
    status: str = "APPROVED",
    approved_by: str = "project-owner",
) -> dict[str, object]:
    return {
        "schema": probe.STARTUP_THRESHOLD_SCHEMA,
        "created_at": created_at or datetime(2026, 9, 2, 11, 50, tzinfo=UTC).isoformat(),
        "status": status,
        "approved_by": approved_by,
        "scope": "model-transport",
        "source": copy.deepcopy(source or fixture_source_state()),
        "materiality": {
            "launch": {
                "milestones": ["first_frame_painted_ms", "first_input_handled_ms"],
                "required_absolute_improvement_ms": 50.0,
                "required_relative_improvement_percent": 10.0,
                "max_p95_regression_percent": 5.0,
            },
            "idle_private": {
                "required_absolute_improvement_mb": 20.0,
                "required_relative_improvement_percent": 10.0,
            },
            "decision_rule": (
                "launch or idle_private; every selected path must satisfy both its absolute "
                "and relative threshold"
            ),
            "cache_rule": (
                "warm and fresh-profile evidence must each meet the materiality rule"
            ),
        },
        "fallback_decision": "keep in-process",
    }


def fixture_startup_sample(
    initial_state: str, *, base: float = 1.0
) -> probe.StartupSample:
    return probe.StartupSample(
        process_created_ms=base,
        process_started_ms=base + 1.0,
        initial_state_ready_ms=base + 2.0,
        window_visible_ms=base + 2.5,
        first_frame_painted_ms=base + 3.0,
        first_input_handled_ms=base + 4.0,
        initial_state=initial_state,
        idle_working_set_mb=base + 5.0,
        idle_private_mb=base + 6.0,
        peak_working_set_mb=base + 7.0,
        page_faults=int(base + 8),
        threads=int(base + 9),
    )


def fixture_preflight(
    executable: dict[str, object], host: dict[str, object]
) -> dict[str, object]:
    return {
        "executable": {
            "byte_count": executable["byte_count"],
            "sha256": executable["sha256"],
            "format": "PE32+",
            "machine": "x86_64",
            "hash_verified": True,
        },
        "environment": copy.deepcopy(host["environment"]),
    }


def fixture_startup_evidence(
    labels: tuple[str, ...] = ("bare",),
    *,
    rounds: int = 10,
    source: dict[str, object] | None = None,
    host: dict[str, object] | None = None,
    measurement_started_at: datetime | None = None,
    cache_state: str = "warm",
) -> dict[str, object]:
    source_value = copy.deepcopy(source or fixture_source_state())
    host_value = copy.deepcopy(host or fixture_host_context())
    started_at = measurement_started_at or datetime(2026, 9, 2, 12, 0, tzinfo=UTC)
    quiet = fixture_quiet_evidence(
        created_at=(started_at - timedelta(minutes=1)).isoformat(),
        source=source_value,
        host=host_value,
    )
    state_map = {
        "bare": "bare",
        "full": "welcome",
        "no-model": "welcome",
        "opt-3": "welcome",
        "opt-s": "welcome",
    }
    variants: list[dict[str, object]] = []
    preflight: dict[str, object] = {}
    parsed_samples: list[tuple[probe.StartupSample, ...]] = []
    sample_count = rounds * (2 if len(labels) == 2 else 1)
    for index, label in enumerate(labels, start=1):
        executable = fixture_fingerprint(200 + index)
        build = fixture_build_evidence(label, source=source_value, executable=executable)
        samples = tuple(
            fixture_startup_sample(state_map[label], base=10.0 + index)
            for _ in range(sample_count)
        )
        variants.append(
            {
                "label": label,
                "executable": copy.deepcopy(executable),
                "build": build,
                "samples": [sample.evidence() for sample in samples],
                "summary": probe.startup_summary(samples),
            }
        )
        preflight[label] = fixture_preflight(executable, host_value)
        parsed_samples.append(samples)

    evidence: dict[str, object] = {
        "schema": probe.STARTUP_EVIDENCE_SCHEMA,
        "created_at": (started_at + timedelta(minutes=1)).isoformat(),
        "measurement_started_at": started_at.isoformat(),
        "command": ["probe.py", "startup", "--milestones"],
        "source": source_value,
        "target": probe.GOAL04_TARGET,
        "profile": "release",
        "host": host_value,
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
        "warmup_launches_per_variant": 2,
        "idle_settle_seconds": 1.0,
        "instrumentation": {
            "schema": probe.STARTUP_TRACE_SCHEMA,
            "input": "Win32 SendInput VK_F24 -> GPUI action acknowledgement",
            "first_frame": (
                "GPUI post-render callback for the first application frame; "
                "not a DWM presentation timestamp"
            ),
            "comparison_scope": "enabled identically for every compared variant",
        },
        "decision_scope": (
            "model-transport" if labels == ("full", "no-model") else "diagnostic"
        ),
        "threshold": None,
        "threshold_evaluation": None,
        "quiet_gate": quiet,
        "preflight": preflight,
        "variants": variants,
    }
    if labels == ("full", "no-model"):
        threshold = fixture_threshold_evidence(
            created_at=(started_at - timedelta(minutes=2)).isoformat(),
            source=source_value,
        )
        evidence["threshold"] = {
            "artifact": fixture_fingerprint(700),
            "record": probe.canonical_threshold_evidence(threshold),
        }
    if len(parsed_samples) == 2:
        evidence["comparison"] = probe.milestone_comparison(
            parsed_samples[0], parsed_samples[1]
        )
    if labels == ("full", "no-model"):
        evidence["threshold_evaluation"] = probe.evaluate_model_threshold(
            parsed_samples[0], parsed_samples[1], evidence["threshold"]
        )
    return evidence


def fixture_model_first_use_evidence() -> dict[str, object]:
    source = fixture_source_state()
    host = fixture_host_context()
    started_at = datetime(2026, 9, 2, 12, 0, tzinfo=UTC)
    quiet = fixture_quiet_evidence(
        created_at=(started_at - timedelta(minutes=1)).isoformat(),
        source=source,
        host=host,
    )
    full_build = fixture_build_evidence(
        "full", source=source, executable=fixture_fingerprint(801)
    )
    test_build = fixture_build_evidence(
        "model-first-use",
        source=source,
        executable=fixture_fingerprint(802),
    )
    samples = [100.0 + index for index in range(10)]
    return {
        "schema": probe.MODEL_FIRST_USE_EVIDENCE_SCHEMA,
        "created_at": (started_at + timedelta(minutes=1)).isoformat(),
        "measurement_started_at": started_at.isoformat(),
        "command": ["probe.py", "model-first-use"],
        "source": source,
        "host": host,
        "target": probe.GOAL04_TARGET,
        "profile": "release",
        "rounds": 10,
        "warmup_runs": 2,
        "cache_state": probe.model_first_use_cache_state(2),
        "quiet_gate": quiet,
        "full_application_build": full_build,
        "test_build": test_build,
        "executable": copy.deepcopy(test_build["executable"]),
        "samples_us": samples,
        "summary": {
            "median_us": probe.median(samples),
            "p95_us": metrics.nearest_rank_percentile(samples, 0.95),
        },
        "measurement": {
            "protocol": "first transport initialization plus first loopback HTTP request",
            "subsequent_request": (
                "executed only to preserve the test contract; not reported"
            ),
            "ablated_result": "not applicable; model transport is absent",
        },
    }


def fixture_model_transport_decision_evidence() -> dict[str, object]:
    warm = fixture_startup_evidence(("full", "no-model"), cache_state="warm")
    fresh = fixture_startup_evidence(
        ("full", "no-model"), cache_state="fresh-profile"
    )
    variants = warm["variants"]
    assert isinstance(variants, list)

    def input_summary(
        evidence: dict[str, object], cache_state: str, seed: int
    ) -> dict[str, object]:
        quiet = evidence["quiet_gate"]
        evaluation = evidence["threshold_evaluation"]
        assert isinstance(quiet, dict)
        assert isinstance(evaluation, dict)
        return {
            "artifact": fixture_fingerprint(seed),
            "cache_state": cache_state,
            "startup_created_at": evidence["created_at"],
            "quiet_gate_created_at": quiet["created_at"],
            "materiality_met": evaluation["materiality_met"],
        }

    warm_input = input_summary(warm, "warm", 901)
    fresh_input = input_summary(fresh, "fresh-profile", 902)
    return {
        "schema": probe.MODEL_TRANSPORT_DECISION_SCHEMA,
        "created_at": datetime(2026, 9, 2, 13, 0, tzinfo=UTC).isoformat(),
        "status": "APPROVED",
        "approved_by": "project-owner",
        "command": ["probe.py", "decide-goal04", "--owner-approved"],
        "source": warm["source"],
        "host": warm["host"],
        "threshold": warm["threshold"],
        "inputs": {"warm": warm_input, "fresh_profile": fresh_input},
        "variant_fingerprints": {
            variant["label"]: {
                "byte_count": variant["executable"]["byte_count"],
                "sha256": variant["executable"]["sha256"],
            }
            for variant in variants
        },
        "materiality": {
            "warm": warm_input["materiality_met"],
            "fresh_profile": fresh_input["materiality_met"],
            "both": False,
        },
        "decision": "keep in-process",
        "authorization": "no model transport extraction authorized",
    }


def fingerprint_mock(value: dict[str, object]) -> mock.Mock:
    return mock.Mock(evidence=mock.Mock(return_value=value))


@contextmanager
def goal04_contract() -> Iterator[None]:
    with mock.patch.object(goal04, "rust_target", return_value=probe.GOAL04_TARGET):
        yield


@contextmanager
def build_manifest(
    seed: int,
) -> Iterator[tuple[dict[str, object], dict[str, object], Path, Path]]:
    source = fixture_source_state()
    evidence = fixture_build_evidence(
        "full", source=source, executable=fixture_fingerprint(seed)
    )
    with tempfile.TemporaryDirectory() as directory:
        manifest = Path(directory) / "full.json"
        executable = Path(directory) / "markturbo.exe"
        manifest.write_text(json.dumps(evidence), encoding="utf-8")
        executable.write_bytes(b"exe")
        yield source, evidence, manifest, executable
