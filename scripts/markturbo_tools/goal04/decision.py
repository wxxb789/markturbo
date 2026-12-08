"""Goal 04 threshold rules and model-transport decision evidence."""

from __future__ import annotations

import argparse
import sys
from datetime import UTC, datetime
from pathlib import Path
from statistics import median

from ..metrics import inclusive_p95
from .common import (
    MODEL_TRANSPORT_DECISIONS,
    MODEL_TRANSPORT_DECISION_SCHEMA,
    STARTUP_THRESHOLD_SCHEMA,
    StartupSample,
    finite_number,
    parse_evidence_time,
    read_evidence_object,
    require_distinct_output_path,
    safe_command,
    validate_fingerprint,
    validate_goal04_host_context,
    validate_safe_command_list,
    validate_source_state,
)


def evaluate_model_threshold(
    full: tuple[StartupSample, ...],
    no_model: tuple[StartupSample, ...],
    threshold: dict[str, object],
) -> dict[str, object]:
    from .startup import milestone_comparison

    record = threshold["record"]
    assert isinstance(record, dict)
    materiality = record["materiality"]
    assert isinstance(materiality, dict)
    launch_rule = materiality["launch"]
    idle_rule = materiality["idle_private"]
    assert isinstance(launch_rule, dict)
    assert isinstance(idle_rule, dict)
    comparison = milestone_comparison(full, no_model)

    launch: dict[str, object] = {}
    launch_met = False
    for field in launch_rule["milestones"]:
        summary = comparison[field]
        full_median = median(summary["paired_a"])
        no_model_median = median(summary["paired_b"])
        improvement = full_median - no_model_median
        relative = improvement / full_median * 100
        full_p95 = inclusive_p95([float(getattr(sample, field)) for sample in full])
        no_model_p95 = inclusive_p95(
            [float(getattr(sample, field)) for sample in no_model]
        )
        p95_regression = (no_model_p95 - full_p95) / full_p95 * 100
        met = (
            improvement >= launch_rule["required_absolute_improvement_ms"]
            and relative >= launch_rule["required_relative_improvement_percent"]
            and p95_regression <= launch_rule["max_p95_regression_percent"]
        )
        launch[field] = {
            "full_paired_median_ms": full_median,
            "no_model_paired_median_ms": no_model_median,
            "improvement_ms": improvement,
            "improvement_percent": relative,
            "full_raw_p95_ms": full_p95,
            "no_model_raw_p95_ms": no_model_p95,
            "p95_regression_percent": p95_regression,
            "material": met,
        }
        launch_met = launch_met or met

    idle_summary = comparison["idle_private_mb"]
    full_idle = median(idle_summary["paired_a"])
    no_model_idle = median(idle_summary["paired_b"])
    idle_improvement = full_idle - no_model_idle
    idle_relative = idle_improvement / full_idle * 100
    idle_met = (
        idle_improvement >= idle_rule["required_absolute_improvement_mb"]
        and idle_relative >= idle_rule["required_relative_improvement_percent"]
    )
    material = launch_met or idle_met
    return {
        "statistics": {
            "median": "median of per-round A-B-B-A pair means",
            "p95": "inclusive p95 of raw samples",
            "direction": "positive values favor no-model over full",
        },
        "launch": launch,
        "idle_private": {
            "full_paired_median_mb": full_idle,
            "no_model_paired_median_mb": no_model_idle,
            "improvement_mb": idle_improvement,
            "improvement_percent": idle_relative,
            "material": idle_met,
        },
        "materiality_met": material,
        "automatic_result": None if material else record["fallback_decision"],
    }


def validate_threshold_evidence(evidence: dict[str, object]) -> None:
    if evidence.get("schema") != STARTUP_THRESHOLD_SCHEMA:
        raise ValueError("invalid Goal 04 threshold evidence schema")
    parse_evidence_time(evidence.get("created_at"), "threshold evidence created_at")
    if evidence.get("status") != "APPROVED" or evidence.get("approved_by") != "project-owner":
        raise ValueError("model-transport threshold is not owner-approved")
    if evidence.get("scope") != "model-transport":
        raise ValueError("threshold evidence has the wrong decision scope")
    validate_source_state(evidence.get("source"))
    materiality = evidence.get("materiality")
    if not isinstance(materiality, dict):
        raise ValueError("threshold evidence is missing materiality rules")
    launch = materiality.get("launch")
    idle = materiality.get("idle_private")
    if not isinstance(launch, dict) or not isinstance(idle, dict):
        raise ValueError("threshold evidence is missing launch or idle rules")
    if launch.get("milestones") != [
        "first_frame_painted_ms",
        "first_input_handled_ms",
    ]:
        raise ValueError("threshold evidence launch milestones do not match Goal 04")
    positive = (
        launch.get("required_absolute_improvement_ms"),
        launch.get("required_relative_improvement_percent"),
        idle.get("required_absolute_improvement_mb"),
        idle.get("required_relative_improvement_percent"),
    )
    if not all(finite_number(value) and value > 0 for value in positive):
        raise ValueError("threshold evidence improvements must be positive")
    p95 = launch.get("max_p95_regression_percent")
    if not finite_number(p95) or p95 < 0:
        raise ValueError("threshold evidence p95 limit is invalid")
    if materiality.get("decision_rule") != (
        "launch or idle_private; every selected path must satisfy both its absolute "
        "and relative threshold"
    ):
        raise ValueError("threshold evidence decision rule does not match")
    if materiality.get("cache_rule") != (
        "warm and fresh-profile evidence must each meet the materiality rule"
    ):
        raise ValueError("threshold evidence cache rule does not match")
    if evidence.get("fallback_decision") != "keep in-process":
        raise ValueError("threshold evidence fallback decision does not match")


def canonical_threshold_evidence(evidence: dict[str, object]) -> dict[str, object]:
    validate_threshold_evidence(evidence)
    materiality = evidence["materiality"]
    assert isinstance(materiality, dict)
    launch = materiality["launch"]
    idle = materiality["idle_private"]
    assert isinstance(launch, dict)
    assert isinstance(idle, dict)
    return {
        "schema": STARTUP_THRESHOLD_SCHEMA,
        "created_at": evidence["created_at"],
        "status": "APPROVED",
        "approved_by": "project-owner",
        "scope": "model-transport",
        "source": evidence["source"],
        "materiality": {
            "launch": {
                "milestones": list(launch["milestones"]),
                "required_absolute_improvement_ms": launch[
                    "required_absolute_improvement_ms"
                ],
                "required_relative_improvement_percent": launch[
                    "required_relative_improvement_percent"
                ],
                "max_p95_regression_percent": launch["max_p95_regression_percent"],
            },
            "idle_private": {
                "required_absolute_improvement_mb": idle[
                    "required_absolute_improvement_mb"
                ],
                "required_relative_improvement_percent": idle[
                    "required_relative_improvement_percent"
                ],
            },
            "decision_rule": materiality["decision_rule"],
            "cache_rule": materiality["cache_rule"],
        },
        "fallback_decision": "keep in-process",
    }


def load_threshold_evidence(
    path: Path,
    *,
    source: dict[str, object],
    checked_at: datetime,
) -> dict[str, object]:
    from ..native.runtime import sha256_file

    evidence = canonical_threshold_evidence(read_evidence_object(path))
    if evidence["source"] != source:
        raise ValueError("threshold evidence was approved for a different source state")
    approved_at = parse_evidence_time(
        evidence["created_at"], "threshold evidence created_at"
    )
    if approved_at > checked_at.astimezone(UTC):
        raise ValueError("threshold evidence was created after measurement began")
    return {
        "artifact": sha256_file(path).evidence(),
        "record": evidence,
    }


def startup_decision_input(
    path: Path, cache_state: str
) -> tuple[dict[str, object], dict[str, object]]:
    from ..native.runtime import sha256_file
    from .startup import validate_startup_evidence

    evidence = read_evidence_object(path)
    validate_startup_evidence(evidence)
    variants = evidence.get("variants")
    if (
        evidence.get("decision_scope") != "model-transport"
        or evidence.get("cache_state") != cache_state
        or not isinstance(variants, list)
        or [variant.get("label") for variant in variants if isinstance(variant, dict)]
        != ["full", "no-model"]
    ):
        raise ValueError(f"{cache_state} input is not model-transport startup evidence")
    evaluation = evidence.get("threshold_evaluation")
    quiet = evidence.get("quiet_gate")
    if (
        not isinstance(evaluation, dict)
        or not isinstance(evaluation.get("materiality_met"), bool)
        or not isinstance(quiet, dict)
    ):
        raise ValueError(f"{cache_state} input is missing its threshold evaluation")
    return evidence, {
        "artifact": sha256_file(path).evidence(),
        "cache_state": cache_state,
        "startup_created_at": evidence["created_at"],
        "quiet_gate_created_at": quiet["created_at"],
        "materiality_met": evaluation["materiality_met"],
    }


def validate_model_transport_decision_evidence(evidence: dict[str, object]) -> None:
    if evidence.get("schema") != MODEL_TRANSPORT_DECISION_SCHEMA:
        raise ValueError("invalid Goal 04 model-transport decision schema")
    parse_evidence_time(evidence.get("created_at"), "decision created_at")
    if evidence.get("status") != "APPROVED" or evidence.get("approved_by") != "project-owner":
        raise ValueError("model-transport decision is not owner-approved")
    source = evidence.get("source")
    validate_source_state(source)
    validate_goal04_host_context(evidence.get("host"))
    threshold = evidence.get("threshold")
    if not isinstance(threshold, dict) or set(threshold) != {"artifact", "record"}:
        raise ValueError("model-transport decision is missing its threshold")
    validate_fingerprint(threshold.get("artifact"), "threshold artifact")
    record = threshold.get("record")
    if (
        not isinstance(record, dict)
        or canonical_threshold_evidence(record) != record
        or record.get("source") != source
    ):
        raise ValueError("model-transport decision threshold is invalid")
    inputs = evidence.get("inputs")
    if not isinstance(inputs, dict) or set(inputs) != {"warm", "fresh_profile"}:
        raise ValueError("model-transport decision inputs are invalid")
    materiality: dict[str, bool] = {}
    for key, cache_state in (("warm", "warm"), ("fresh_profile", "fresh-profile")):
        value = inputs.get(key)
        if not isinstance(value, dict) or set(value) != {
            "artifact",
            "cache_state",
            "startup_created_at",
            "quiet_gate_created_at",
            "materiality_met",
        }:
            raise ValueError("model-transport decision input is invalid")
        validate_fingerprint(value.get("artifact"), "startup evidence artifact")
        parse_evidence_time(value.get("startup_created_at"), "startup created_at")
        parse_evidence_time(value.get("quiet_gate_created_at"), "quiet gate created_at")
        if value.get("cache_state") != cache_state or not isinstance(
            value.get("materiality_met"), bool
        ):
            raise ValueError("model-transport decision input is invalid")
        materiality[key] = value["materiality_met"]
    expected_materiality = {
        "warm": materiality["warm"],
        "fresh_profile": materiality["fresh_profile"],
        "both": materiality["warm"] and materiality["fresh_profile"],
    }
    if evidence.get("materiality") != expected_materiality:
        raise ValueError("model-transport decision materiality is invalid")
    fingerprints = evidence.get("variant_fingerprints")
    if not isinstance(fingerprints, dict) or set(fingerprints) != {"full", "no-model"}:
        raise ValueError("model-transport decision variants are invalid")
    validate_fingerprint(fingerprints.get("full"), "full executable")
    validate_fingerprint(fingerprints.get("no-model"), "no-model executable")
    decision = evidence.get("decision")
    if decision not in MODEL_TRANSPORT_DECISIONS:
        raise ValueError("model-transport decision is invalid")
    if not expected_materiality["both"] and decision != "keep in-process":
        raise ValueError("below-threshold evidence must keep model transport in-process")
    authorization = (
        "model transport extraction authorized"
        if decision == "isolate in a worker"
        else "no model transport extraction authorized"
    )
    if evidence.get("authorization") != authorization:
        raise ValueError("model-transport decision authorization is invalid")
    validate_safe_command_list(
        evidence.get("command"), "model-transport decision command is not content-free"
    )


def cmd_decide_goal04(a: argparse.Namespace) -> None:
    from ..native.runtime import write_evidence

    pkg = sys.modules[__package__ or "scripts.markturbo_tools.goal04"]
    current_source_state = pkg.source_state
    load_decision_input = pkg.startup_decision_input

    if not a.owner_approved:
        sys.exit("--owner-approved is required to write the Goal 04 decision")
    try:
        require_distinct_output_path(
            a.evidence,
            a.warm_evidence,
            a.fresh_profile_evidence,
        )
        warm, warm_summary = load_decision_input(a.warm_evidence, "warm")
        fresh, fresh_summary = load_decision_input(
            a.fresh_profile_evidence, "fresh-profile"
        )
    except ValueError as error:
        sys.exit(str(error))
    if (
        warm.get("source") != fresh.get("source")
        or warm.get("host") != fresh.get("host")
        or warm.get("threshold") != fresh.get("threshold")
    ):
        sys.exit("warm and fresh-profile evidence do not share source, host and threshold")
    if warm.get("source") != current_source_state():
        sys.exit("startup evidence does not match the current source state; rerun measurement")
    warm_variants = warm["variants"]
    fresh_variants = fresh["variants"]
    assert isinstance(warm_variants, list)
    assert isinstance(fresh_variants, list)
    if any(
        warm_variant.get("build") != fresh_variant.get("build")
        for warm_variant, fresh_variant in zip(warm_variants, fresh_variants, strict=True)
    ):
        sys.exit("warm and fresh-profile evidence do not use the same builds")
    both_material = bool(
        warm_summary["materiality_met"] and fresh_summary["materiality_met"]
    )
    if not both_material and a.decision != "keep in-process":
        sys.exit("below-threshold evidence requires the keep in-process decision")
    variant_fingerprints = {
        variant["label"]: {
            "byte_count": variant["executable"]["byte_count"],
            "sha256": variant["executable"]["sha256"],
        }
        for variant in warm_variants
    }
    evidence: dict[str, object] = {
        "schema": MODEL_TRANSPORT_DECISION_SCHEMA,
        "created_at": datetime.now(UTC).isoformat(),
        "status": "APPROVED",
        "approved_by": "project-owner",
        "command": safe_command(),
        "source": warm["source"],
        "host": warm["host"],
        "threshold": warm["threshold"],
        "inputs": {
            "warm": warm_summary,
            "fresh_profile": fresh_summary,
        },
        "variant_fingerprints": variant_fingerprints,
        "materiality": {
            "warm": warm_summary["materiality_met"],
            "fresh_profile": fresh_summary["materiality_met"],
            "both": both_material,
        },
        "decision": a.decision,
        "authorization": (
            "model transport extraction authorized"
            if a.decision == "isolate in a worker"
            else "no model transport extraction authorized"
        ),
    }
    write_evidence(a.evidence, evidence, validate_model_transport_decision_evidence)
    print(
        f"Goal 04 decision: {a.decision}; "
        f"materiality in both cache modes={both_material}"
    )
