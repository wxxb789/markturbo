"""Content-free Goal 06 owner judgments, evidence validation, and thresholds."""

from __future__ import annotations

import json
import re
from collections.abc import Mapping, Sequence
from datetime import UTC, datetime
from pathlib import Path

from .corpus import (
    ArtifactMetadata,
    CORPUS_RELATIVE,
    EvaluationError,
    EXPECTED_ARTIFACT_COUNT,
    is_within,
    ManifestVerification,
    REPO,
    verify_manifest,
)


EVIDENCE_SCHEMA = "markturbo-goal-06-evaluation-v1"
REFERENCE_MODEL_REPORTED_ID = "gpt-5.6-terra"
MIN_USEFUL_COUNT = 10
MIN_SURFACED_ITEM_COUNT = 45
MAX_FALSE_SOURCE_ANCHOR_COUNT = 0
MAX_MATERIALLY_MISLEADING_COUNT = 1
MAX_QUESTION_COUNT = 5
ARTIFACT_ID_PATTERN = re.compile(r"(?:TP|SP|AI|AS)-[0-9]{2}")
ITEM_ID_PATTERN = re.compile(r"(?:TP|SP|AI|AS)-[0-9]{2}-HI-[0-9]{2}")
MODEL_ID_PATTERN = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}")
TIMESTAMP_PATTERN = re.compile(
    r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?(?:Z|[+-][0-9]{2}:[0-9]{2})"
)


class OwnerInputRequired(EvaluationError):
    """The offline runner cannot proceed without owner-local judgments."""


def _safe_artifact_id(value: object) -> str:
    if not isinstance(value, str) or ARTIFACT_ID_PATTERN.fullmatch(value) is None:
        raise EvaluationError("artifact_id is invalid")
    return value


def _safe_item_ids(
    value: object,
    *,
    field: str,
    allowed_item_ids: frozenset[str] | None = None,
) -> list[str]:
    if not isinstance(value, list):
        raise EvaluationError(f"{field} must be a list")
    result: list[str] = []
    for item in value:
        if not isinstance(item, str) or ITEM_ID_PATTERN.fullmatch(item) is None:
            raise EvaluationError(f"{field} contains an invalid item identifier")
        if allowed_item_ids is not None and item not in allowed_item_ids:
            raise EvaluationError(f"{field} contains an item not fixed for this artifact")
        result.append(item)
    if result != sorted(set(result)):
        raise EvaluationError(f"{field} must be sorted and duplicate-free")
    return result


def _safe_timestamp(value: object) -> str:
    if not isinstance(value, str) or TIMESTAMP_PATTERN.fullmatch(value) is None:
        raise EvaluationError("created_at must be an RFC 3339 timestamp")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as error:
        raise EvaluationError("created_at must be an RFC 3339 timestamp") from error
    if parsed.tzinfo is None:
        raise EvaluationError("created_at must be an RFC 3339 timestamp")
    return value


def _safe_model_id(value: object) -> str | None:
    if value is None:
        return None
    if (
        not isinstance(value, str)
        or MODEL_ID_PATTERN.fullmatch(value) is None
        or value.lower().startswith(
            (
                "sk-",
                "sk_",
                "gsk_",
                "xai-",
                "hf_",
                "ghp_",
                "github_pat_",
                "glpat-",
                "glpat_",
                "bearer-",
                "bearer_",
            )
        )
        or value.startswith(("AIza", "AKIA"))
        or "://" in value
        or value.startswith("/")
        or re.fullmatch(r"[A-Za-z]:[\\/].*", value) is not None
    ):
        raise EvaluationError("model_reported_id is invalid")
    return value


def _safe_nonnegative_count(value: object, *, field: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise EvaluationError(f"{field} must be a non-negative integer")
    return value


def _created_at(value: str | None) -> str:
    if value is None:
        return datetime.now(UTC).replace(microsecond=0).isoformat().replace("+00:00", "Z")
    return _safe_timestamp(value)


def _base_configuration() -> dict[str, object]:
    return {
        "provider_wire_format": "openai-responses",
        "model_requested": REFERENCE_MODEL_REPORTED_ID,
        "reasoning_effort": "medium",
        "max_output_tokens": 8192,
        "sampling": "provider-defaults-omitted",
        "prompt_version": "review-v1",
        "tools": False,
        "browsing": False,
        "memory": False,
        "agent_actions": False,
    }


def _result_scaffold(verification: ManifestVerification, artifact: ArtifactMetadata) -> dict[str, object]:
    return {
        "artifact_id": artifact.artifact_id,
        "corpus_version": verification.corpus_version,
        "manifest_sha256": verification.manifest_sha256,
        "artifact_sha256": artifact.sha256,
        "artifact_byte_count": artifact.byte_count,
        "status": "awaiting_owner_input",
        "decoded_completely": None,
        "surfaced_item_ids": [],
        "unsupported_claim_ids": [],
        "unsupported_claim_count": None,
        "false_source_anchor_count": None,
        "boilerplate_question_count": None,
        "question_count": None,
        "materially_misleading": None,
        "usefulness": None,
        "model_reported_id": None,
    }


def scaffold_evidence(
    verification: ManifestVerification,
    *,
    created_at: str | None = None,
    reason: str = "owner_local_response_inputs_required",
) -> dict[str, object]:
    """Return a fail-closed 12-artifact evidence scaffold."""

    evidence = {
        "schema": EVIDENCE_SCHEMA,
        "created_at": _created_at(created_at),
        "corpus": {
            "version": verification.corpus_version,
            "manifest_sha256": verification.manifest_sha256,
            "artifact_count": len(verification.artifacts),
        },
        "configuration": _base_configuration(),
        "artifact_metadata": [artifact.evidence() for artifact in verification.artifacts],
        "results": [_result_scaffold(verification, artifact) for artifact in verification.artifacts],
        "evaluation": {
            "status": "not_evaluated",
            "eligible_for_threshold": False,
            "reason": reason,
        },
    }
    validate_evidence(evidence, verification=verification)
    return evidence


_OWNER_INPUT_KEYS = frozenset(
    {
        "artifact_id",
        "decoded_completely",
        "surfaced_item_ids",
        "unsupported_claim_ids",
        "unsupported_claim_count",
        "false_source_anchor_count",
        "boilerplate_question_count",
        "question_count",
        "materially_misleading",
        "usefulness",
        "model_reported_id",
    }
)


def _load_owner_input(
    value: object,
    *,
    artifact_id: str,
    allowed_item_ids: frozenset[str],
) -> dict[str, object]:
    if not isinstance(value, dict) or set(value) != _OWNER_INPUT_KEYS:
        raise EvaluationError("owner-local input must contain metadata-only judgment fields")
    if _safe_artifact_id(value.get("artifact_id")) != artifact_id:
        raise EvaluationError("owner-local input artifact_id does not match its artifact")
    decoded = value.get("decoded_completely")
    if not isinstance(decoded, bool):
        raise EvaluationError("decoded_completely must be boolean")
    surfaced_item_ids = _safe_item_ids(
        value.get("surfaced_item_ids"),
        field="surfaced_item_ids",
        allowed_item_ids=allowed_item_ids,
    )
    unsupported_claim_ids = _safe_item_ids(
        value.get("unsupported_claim_ids"),
        field="unsupported_claim_ids",
        allowed_item_ids=allowed_item_ids,
    )
    unsupported_claim_count = _safe_nonnegative_count(
        value.get("unsupported_claim_count"), field="unsupported_claim_count"
    )
    if unsupported_claim_count < len(unsupported_claim_ids):
        raise EvaluationError("unsupported_claim_count cannot be below unsupported_claim_ids")
    _safe_nonnegative_count(
        value.get("false_source_anchor_count"), field="false_source_anchor_count"
    )
    _safe_nonnegative_count(
        value.get("boilerplate_question_count"), field="boilerplate_question_count"
    )
    disqualified_hits = set(surfaced_item_ids) & set(unsupported_claim_ids)
    if disqualified_hits:
        raise EvaluationError("a surfaced item cannot also be unsupported")
    question_count = value.get("question_count")
    if (
        not isinstance(question_count, int)
        or isinstance(question_count, bool)
        or not 0 <= question_count <= MAX_QUESTION_COUNT
    ):
        raise EvaluationError("question_count must be an integer from 0 through 5")
    materially_misleading = value.get("materially_misleading")
    if not isinstance(materially_misleading, bool):
        raise EvaluationError("materially_misleading must be boolean")
    usefulness = value.get("usefulness")
    if usefulness not in {"useful", "not_useful"}:
        raise EvaluationError("usefulness must be useful or not_useful")
    if _safe_model_id(value.get("model_reported_id")) is None:
        raise EvaluationError("recorded owner-local input requires model_reported_id")
    return dict(value)


def load_owner_inputs(
    directory: Path,
    verification: ManifestVerification,
) -> dict[str, dict[str, object]]:
    """Read one metadata-only JSON judgment per artifact from an owner-local directory."""

    if not directory.is_dir():
        raise OwnerInputRequired("owner-local response inputs are required")
    artifact_ids = [artifact.artifact_id for artifact in verification.artifacts]
    expected = set(artifact_ids)
    loaded: dict[str, dict[str, object]] = {}
    for artifact_id in artifact_ids:
        path = directory / f"{artifact_id}.json"
        if not path.is_file() or path.is_symlink():
            raise OwnerInputRequired("owner-local response inputs are incomplete")
        try:
            value = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, UnicodeDecodeError, json.JSONDecodeError) as error:
            raise EvaluationError("owner-local response input is not valid JSON") from error
        loaded[artifact_id] = _load_owner_input(
            value,
            artifact_id=artifact_id,
            allowed_item_ids=verification.item_ids_for(artifact_id),
        )
    extras = {
        path.stem
        for path in directory.glob("*.json")
        if path.is_file() and not path.is_symlink()
    } - expected
    if extras:
        raise EvaluationError("owner-local response directory contains an unknown artifact")
    return loaded


def _record_from_owner_input(
    verification: ManifestVerification,
    artifact: ArtifactMetadata,
    owner_input: Mapping[str, object],
) -> dict[str, object]:
    value = _load_owner_input(
        dict(owner_input),
        artifact_id=artifact.artifact_id,
        allowed_item_ids=verification.item_ids_for(artifact.artifact_id),
    )
    return {
        "artifact_id": artifact.artifact_id,
        "corpus_version": verification.corpus_version,
        "manifest_sha256": verification.manifest_sha256,
        "artifact_sha256": artifact.sha256,
        "artifact_byte_count": artifact.byte_count,
        "status": "recorded",
        "decoded_completely": value["decoded_completely"],
        "surfaced_item_ids": value["surfaced_item_ids"],
        "unsupported_claim_ids": value["unsupported_claim_ids"],
        "unsupported_claim_count": value["unsupported_claim_count"],
        "false_source_anchor_count": value["false_source_anchor_count"],
        "boilerplate_question_count": value["boilerplate_question_count"],
        "question_count": value["question_count"],
        "materially_misleading": value["materially_misleading"],
        "usefulness": value["usefulness"],
        "model_reported_id": value["model_reported_id"],
    }


def evidence_from_owner_inputs(
    verification: ManifestVerification,
    owner_inputs: Mapping[str, Mapping[str, object]],
    *,
    created_at: str | None = None,
) -> dict[str, object]:
    """Build complete evidence from owner-local metadata, never model content."""

    verification = verify_manifest(verification.root)
    expected = {artifact.artifact_id for artifact in verification.artifacts}
    if set(owner_inputs) != expected:
        raise OwnerInputRequired("owner-local response inputs are incomplete")
    results = [
        _record_from_owner_input(verification, artifact, owner_inputs[artifact.artifact_id])
        for artifact in verification.artifacts
    ]
    summary = _result_summary(results)
    evidence = {
        "schema": EVIDENCE_SCHEMA,
        "created_at": _created_at(created_at),
        "corpus": {
            "version": verification.corpus_version,
            "manifest_sha256": verification.manifest_sha256,
            "artifact_count": len(verification.artifacts),
        },
        "configuration": _base_configuration(),
        "artifact_metadata": [artifact.evidence() for artifact in verification.artifacts],
        "results": results,
        "evaluation": {
            "status": "recorded",
            "eligible_for_threshold": _eligible(summary),
            **summary,
            "contract_reference": "PRODUCT.md#review-evaluation-contract",
        },
    }
    validate_evidence(evidence, verification=verification)
    return evidence


def _result_summary(results: Sequence[Mapping[str, object]]) -> dict[str, object]:
    surfaced = sorted({item for result in results for item in result["surfaced_item_ids"]})
    return {
        "decoded_complete_count": sum(result["decoded_completely"] is True for result in results),
        "useful_count": sum(result["usefulness"] == "useful" for result in results),
        "surfaced_item_count": len(surfaced),
        "materially_misleading_count": sum(result["materially_misleading"] is True for result in results),
        "false_source_anchor_count": sum(int(result["false_source_anchor_count"]) for result in results),
        "max_question_count": max(int(result["question_count"]) for result in results),
        "surfaced_item_ids": surfaced,
    }


def _eligible(summary: Mapping[str, object]) -> bool:
    return (
        summary["decoded_complete_count"] == EXPECTED_ARTIFACT_COUNT
        and summary["useful_count"] >= MIN_USEFUL_COUNT
        and summary["surfaced_item_count"] >= MIN_SURFACED_ITEM_COUNT
        and summary["false_source_anchor_count"] <= MAX_FALSE_SOURCE_ANCHOR_COUNT
        and summary["materially_misleading_count"] <= MAX_MATERIALLY_MISLEADING_COUNT
        and summary["max_question_count"] <= MAX_QUESTION_COUNT
    )


def _validate_result(
    value: object,
    *,
    complete: bool,
    artifact: ArtifactMetadata,
    verification: ManifestVerification,
) -> None:
    required = {
        "artifact_id",
        "corpus_version",
        "manifest_sha256",
        "artifact_sha256",
        "artifact_byte_count",
        "status",
        "decoded_completely",
        "surfaced_item_ids",
        "unsupported_claim_ids",
        "unsupported_claim_count",
        "false_source_anchor_count",
        "boilerplate_question_count",
        "question_count",
        "materially_misleading",
        "usefulness",
        "model_reported_id",
    }
    if not isinstance(value, dict) or set(value) != required:
        raise EvaluationError("invalid evaluation result schema")
    if value["artifact_id"] != artifact.artifact_id:
        raise EvaluationError("evaluation result artifact does not match the verified corpus")
    if value["corpus_version"] != verification.corpus_version:
        raise EvaluationError("evaluation result corpus version is invalid")
    if value["manifest_sha256"] != verification.manifest_sha256:
        raise EvaluationError("evaluation result manifest digest does not match the verified manifest")
    if value["artifact_sha256"] != artifact.sha256:
        raise EvaluationError("evaluation result digest does not match the verified artifact")
    if value["artifact_byte_count"] != artifact.byte_count:
        raise EvaluationError("evaluation result byte count does not match the verified artifact")
    expected_status = "recorded" if complete else "awaiting_owner_input"
    if value["status"] != expected_status:
        raise EvaluationError("evaluation result status is invalid")
    if complete:
        if not isinstance(value["decoded_completely"], bool):
            raise EvaluationError("decoded_completely is invalid")
        if value["question_count"] is None:
            raise EvaluationError("complete result must record question_count")
        if value["materially_misleading"] is None or value["usefulness"] is None:
            raise EvaluationError("complete result must record owner judgments")
    elif any(
        value[field] not in (None, [])
        for field in (
            "decoded_completely",
            "unsupported_claim_count",
            "false_source_anchor_count",
            "boilerplate_question_count",
            "question_count",
            "materially_misleading",
            "usefulness",
        )
    ):
        raise EvaluationError("scaffold result must not invent owner judgments")
    for field in (
        "surfaced_item_ids",
        "unsupported_claim_ids",
    ):
        _safe_item_ids(
            value[field],
            field=field,
            allowed_item_ids=verification.item_ids_for(artifact.artifact_id),
        )
    if complete:
        _load_owner_input(
            {
                "artifact_id": value["artifact_id"],
                "decoded_completely": value["decoded_completely"],
                "surfaced_item_ids": value["surfaced_item_ids"],
                "unsupported_claim_ids": value["unsupported_claim_ids"],
                "unsupported_claim_count": value["unsupported_claim_count"],
                "false_source_anchor_count": value["false_source_anchor_count"],
                "boilerplate_question_count": value["boilerplate_question_count"],
                "question_count": value["question_count"],
                "materially_misleading": value["materially_misleading"],
                "usefulness": value["usefulness"],
                "model_reported_id": value["model_reported_id"],
            },
            artifact_id=value["artifact_id"],
            allowed_item_ids=verification.item_ids_for(artifact.artifact_id),
        )
    else:
        _safe_model_id(value["model_reported_id"])


def validate_evidence(
    value: object,
    *,
    verification: ManifestVerification | None = None,
) -> None:
    """Validate content-free evidence against a fresh, verified corpus manifest."""

    verification = verify_manifest() if verification is None else verify_manifest(verification.root)
    if not isinstance(value, dict):
        raise EvaluationError("evidence root must be an object")
    required = {"schema", "created_at", "corpus", "configuration", "artifact_metadata", "results", "evaluation"}
    if set(value) != required or value["schema"] != EVIDENCE_SCHEMA:
        raise EvaluationError("invalid Goal 06 evidence schema")
    _safe_timestamp(value["created_at"])
    expected_corpus = {
        "version": verification.corpus_version,
        "manifest_sha256": verification.manifest_sha256,
        "artifact_count": EXPECTED_ARTIFACT_COUNT,
    }
    if value["corpus"] != expected_corpus:
        raise EvaluationError("evidence corpus identity does not match the verified manifest")
    if value["configuration"] != _base_configuration():
        raise EvaluationError("evidence configuration does not match the reference configuration")
    artifacts = value["artifact_metadata"]
    expected_artifacts = [artifact.evidence() for artifact in verification.artifacts]
    if artifacts != expected_artifacts:
        raise EvaluationError("evidence artifact metadata does not match the verified manifest")
    results = value["results"]
    if not isinstance(results, list) or len(results) != EXPECTED_ARTIFACT_COUNT:
        raise EvaluationError("evidence results must contain 12 artifacts")
    evaluation = value["evaluation"]
    if not isinstance(evaluation, dict):
        raise EvaluationError("invalid evidence evaluation status")
    complete = evaluation.get("status") == "recorded"
    if complete:
        required_evaluation = {
            "status",
            "eligible_for_threshold",
            "decoded_complete_count",
            "useful_count",
            "surfaced_item_count",
            "materially_misleading_count",
            "false_source_anchor_count",
            "max_question_count",
            "surfaced_item_ids",
            "contract_reference",
        }
        if set(evaluation) != required_evaluation:
            raise EvaluationError("recorded evidence evaluation schema is invalid")
    else:
        if set(evaluation) != {"status", "eligible_for_threshold", "reason"} or evaluation["status"] != "not_evaluated":
            raise EvaluationError("fail-closed evidence evaluation schema is invalid")
        if evaluation["eligible_for_threshold"] is not False or not isinstance(evaluation["reason"], str):
            raise EvaluationError("fail-closed evidence must explain why it is not evaluated")

    for result, artifact in zip(results, verification.artifacts, strict=True):
        _validate_result(result, complete=complete, artifact=artifact, verification=verification)

    if not complete:
        return
    for field in (
        "decoded_complete_count",
        "useful_count",
        "surfaced_item_count",
        "materially_misleading_count",
        "false_source_anchor_count",
        "max_question_count",
    ):
        if not isinstance(evaluation[field], int) or isinstance(evaluation[field], bool) or evaluation[field] < 0:
            raise EvaluationError("recorded evidence summary is invalid")
    if not isinstance(evaluation["surfaced_item_ids"], list):
        raise EvaluationError("recorded evidence surfaced item summary is invalid")
    all_item_ids = frozenset(
        item_id
        for artifact in verification.artifacts
        for item_id in verification.item_ids_for(artifact.artifact_id)
    )
    _safe_item_ids(
        evaluation["surfaced_item_ids"],
        field="evaluation surfaced_item_ids",
        allowed_item_ids=all_item_ids,
    )
    if evaluation["contract_reference"] != "PRODUCT.md#review-evaluation-contract":
        raise EvaluationError("recorded evidence contract reference is invalid")
    expected_summary = _result_summary(results)
    for field, expected_value in expected_summary.items():
        if evaluation[field] != expected_value:
            if field == "surfaced_item_ids":
                raise EvaluationError("recorded evidence surfaced ids do not match results")
            raise EvaluationError("recorded evidence summary does not match results")
    if evaluation["eligible_for_threshold"] is not _eligible(expected_summary):
        raise EvaluationError("recorded evidence eligibility does not match the fixed contract thresholds")


def write_evidence(
    path: Path,
    evidence: Mapping[str, object],
    *,
    root: Path = REPO,
) -> None:
    """Write validated JSON without copying owner-local content into it."""

    root = root.resolve()
    path = path.resolve()
    corpus_root = (root / CORPUS_RELATIVE).resolve()
    if is_within(path, corpus_root):
        raise EvaluationError("evidence path must not be inside the immutable evaluation corpus")
    validate_evidence(dict(evidence), verification=verify_manifest(root))
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    except OSError as error:
        raise EvaluationError("could not write evidence") from error
