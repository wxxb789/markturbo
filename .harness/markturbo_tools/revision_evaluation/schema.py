"""Shared schema constants, domain types, and validation primitives for Goal 07."""

from __future__ import annotations

import hashlib
import json
import os
import re
import weakref
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from types import MappingProxyType

from .. import evaluation
from ..native import evidence as native_evidence
from ..native import goal07 as native_goal07


REPO = evaluation.REPO
CORPUS_RELATIVE = evaluation.CORPUS_RELATIVE
EXPECTED_ARTIFACT_COUNT = evaluation.EXPECTED_ARTIFACT_COUNT
REGISTRY_SCHEMA = "markturbo-goal-07-eligibility-v2"
EVIDENCE_SCHEMA = "markturbo-goal-07-revision-evaluation-v2"
MACHINE_RECEIPT_SCHEMA = "markturbo-goal-07-machine-receipt-v2"
LOCAL_DIFF_RUNNER_SCHEMA = "markturbo-local-diff-receipt-v2"
NATIVE_ACCEPTANCE_SCHEMA = native_goal07.SCHEMA
NATIVE_ACCEPTANCE_SCHEMA_VERSION = native_evidence.SCHEMA_VERSION
NATIVE_REQUIRED_CASE_IDS = frozenset(native_goal07.REQUIRED_CASE_IDS)
REVISION_CONTRACT = (
    "docs/goals/archive/07-apply-only-approved-revisions.md#revision-evaluation-standard"
)
SHA256_PATTERN = re.compile(r"[0-9a-f]{64}")
STABLE_ID_PATTERN = re.compile(r"[A-Za-z0-9][A-Za-z0-9._:-]{0,127}")
REASON_PATTERN = re.compile(r"[a-z0-9][a-z0-9._:-]{0,127}")
TIMESTAMP_PATTERN = re.compile(
    r"[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:"
    r"[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?(?:Z|[+-][0-9]{2}:[0-9]{2})"
)
EMPTY_SHA256 = hashlib.sha256(b"").hexdigest()
MAX_EXTERNAL_JSON_BYTES = 4 * 1024 * 1024
MAX_JSON_INTEGER_DIGITS = 4096
MAX_METADATA_NESTING_DEPTH = 256
MAX_REVISION_OUTPUT_BYTES = 4 * 1024 * 1024
MAX_REVISION_REPLACEMENT_BYTES = 4 * 1024 * 1024
MAX_REVISION_RATIONALE_BYTES = 16 * 1024
MAX_REVISION_CHANGES = 128
MAX_REVISION_HUNKS = 512
_MACHINE_RECEIPT_TRUST_TOKEN = object()
_NATIVE_ACCEPTANCE_TRUST_TOKEN = object()

_REGISTRY_KEYS = frozenset(
    {"schema", "corpus_version", "manifest_sha256", "owner_annotations_sha256", "cases"}
)
_REGISTRY_CASE_KEYS = frozenset(
    {"artifact_id", "eligible", "material_question_ids", "intent_violating_change_ids"}
)
_MACHINE_RECEIPT_KEYS = frozenset(
    {
        "schema",
        "corpus_version",
        "manifest_sha256",
        "runner_schema",
        "runner_executable_sha256",
        "cases",
    }
)
_MACHINE_CASE_KEYS = frozenset(
    {
        "artifact_id",
        "corpus_artifact_sha256",
        "corpus_artifact_byte_count",
        "request_artifact_sha256",
        "request_artifact_byte_count",
        "corpus_artifact_lens",
        "review_scope_sha256",
        "review_scope_byte_count",
        "editable_source_sha256",
        "editable_source_byte_count",
        "source_binding_sha256",
        "changes",
        "answered_material_question_ids",
        "represented_question_ids",
        "intentionally_omitted_question_ids",
        "reject_all",
    }
)
_MACHINE_EXTRA_KEYS = frozenset(
    {
        "review_context_sha256",
        "answers_sha256",
        "raw_revision_response_sha256",
        "proposal_sha256",
        "artifact_lens_sha256",
        "source_revision",
        "source_generation",
        "displayed_diff_sha256",
        "question_coverage",
        "approved_output",
    }
)
_MACHINE_CHANGE_KEYS = frozenset({"change_id", "intent_change_ids", "hunks"})
_MACHINE_HUNK_KEYS = frozenset(
    {
        "hunk_id",
        "source_start",
        "source_end",
        "replacement_sha256",
        "replacement_byte_count",
        "rationale_sha256",
        "rationale_byte_count",
        "displayed_diff_sha256",
        "runner_schema",
        "local_diff_verified",
        "utf8_boundaries_verified",
    }
)
_REJECT_ALL_KEYS = frozenset(
    {"source_sha256", "result_sha256", "source_byte_count", "result_byte_count"}
)
_OWNER_KEYS = frozenset(
    {
        "artifact_id",
        "change_decisions",
        "intent_judgment",
        "question_coverage",
        "clearer_due_to_answered_question",
        "approved_output_sha256",
        "approved_proposal_sha256",
        "approved_decision_set_sha256",
        "approved_decision_file_sha256",
    }
)
_OWNER_DECISION_KEYS = frozenset({"change_id", "decision"})
_QUESTION_COVERAGE_KEYS = frozenset({"question_id", "status"})
_FORBIDDEN_KEYS = frozenset(
    {
        "source",
        "source_text",
        "answer",
        "answers",
        "answer_text",
        "proposal",
        "proposal_text",
        "rationale",
        "absolute_path",
        "path",
        "file_path",
        "api_key",
        "credential",
        "credentials",
        "endpoint_url",
        "request_body",
        "response",
    }
)
_MACHINE_UI_CLAIM_TOKENS = ("dirty", "undo", "trust", "filesystem", "file_path", "endpoint")
_DIFF_RECEIPT_DIGEST_FIELDS = (
    "hunk_id",
    "source_start",
    "source_end",
    "replacement_sha256",
    "replacement_byte_count",
    "rationale_sha256",
    "rationale_byte_count",
    "runner_schema",
    "utf8_boundaries_verified",
)
_MACHINE_CASE_IDENTITY_FIELDS = (
    "corpus_artifact_sha256",
    "corpus_artifact_byte_count",
    "request_artifact_sha256",
    "request_artifact_byte_count",
    "corpus_artifact_lens",
    "review_scope_sha256",
    "review_scope_byte_count",
    "editable_source_sha256",
    "editable_source_byte_count",
    "source_binding_sha256",
)
_APPROVED_OUTPUT_FIELDS = (
    "approved_output_sha256",
    "approved_proposal_sha256",
    "approved_decision_set_sha256",
    "approved_decision_file_sha256",
)


class RevisionEvaluationError(ValueError):
    """A corpus, receipt, registry, or owner judgment is invalid."""


class OwnerInputRequired(RevisionEvaluationError):
    """The record command is missing owner-local input."""


@dataclass(frozen=True)
class EligibilityCase:
    artifact_id: str
    eligible: bool
    material_question_ids: tuple[str, ...]
    intent_violating_change_ids: tuple[str, ...]

    def evidence(self) -> dict[str, object]:
        return {
            "artifact_id": self.artifact_id,
            "eligible": self.eligible,
            "material_question_ids": list(self.material_question_ids),
            "intent_violating_change_ids": list(self.intent_violating_change_ids),
        }


@dataclass(frozen=True)
class EligibilityRegistry:
    schema: str
    corpus_version: str
    manifest_sha256: str
    owner_annotations_sha256: str
    registry_sha256: str
    cases: tuple[EligibilityCase, ...]

    def by_artifact(self) -> dict[str, EligibilityCase]:
        return {case.artifact_id: case for case in self.cases}

    def evidence(self) -> dict[str, object]:
        return {
            "schema": self.schema,
            "corpus_version": self.corpus_version,
            "manifest_sha256": self.manifest_sha256,
            "owner_annotations_sha256": self.owner_annotations_sha256,
            "registry_sha256": self.registry_sha256,
            "owner_approval_required": True,
            "cases": [case.evidence() for case in self.cases],
        }


@dataclass(frozen=True)
class NativeAcceptance:
    raw_sha256: str
    executable_sha256: str
    status: str = "PASS"
    schema: str = NATIVE_ACCEPTANCE_SCHEMA
    trust_token: object | None = None

    def evidence(self) -> dict[str, object]:
        return {
            "schema": self.schema,
            "status": self.status,
            "raw_sha256": self.raw_sha256,
            "executable_sha256": self.executable_sha256,
        }


NativePassEvidence = NativeAcceptance
NativeAcceptanceEvidence = NativeAcceptance


@dataclass(frozen=True)
class _MachineCase:
    artifact_id: str
    corpus_artifact_sha256: str
    corpus_artifact_byte_count: int
    request_artifact_sha256: str
    request_artifact_byte_count: int
    corpus_artifact_lens: str
    review_scope_sha256: str
    review_scope_byte_count: int
    editable_source_sha256: str
    editable_source_byte_count: int
    source_binding_sha256: str
    changes: tuple[Mapping[str, object], ...]
    answered_material_question_ids: tuple[str, ...]
    represented_question_ids: tuple[str, ...]
    intentionally_omitted_question_ids: tuple[str, ...]
    reject_all: Mapping[str, object]
    extra_facts: Mapping[str, object]


def _freeze(value: object) -> object:
    if isinstance(value, Mapping):
        return MappingProxyType({key: _freeze(nested) for key, nested in value.items()})
    if isinstance(value, (list, tuple)):
        return tuple(_freeze(item) for item in value)
    return value


def _copy(value: object) -> object:
    if isinstance(value, Mapping):
        return {key: _copy(nested) for key, nested in value.items()}
    if isinstance(value, tuple):
        return [_copy(item) for item in value]
    return value


@dataclass(frozen=True)
class MachineReceipt:
    schema: str
    corpus_version: str
    manifest_sha256: str
    runner_schema: str
    runner_executable_sha256: str
    receipt_sha256: str
    normalized_sha256: str
    cases: tuple[tuple[str, Mapping[str, object]], ...]
    trust_token: object | None = None

    def __post_init__(self) -> None:
        object.__setattr__(
            self,
            "cases",
            tuple((artifact_id, _freeze(case)) for artifact_id, case in self.cases),
        )

    def by_artifact(self) -> dict[str, dict[str, object]]:
        return {
            artifact_id: _copy(case)  # type: ignore[return-value]
            for artifact_id, case in self.cases
        }

    def evidence(self) -> dict[str, object]:
        return {
            "schema": self.schema,
            "corpus_version": self.corpus_version,
            "manifest_sha256": self.manifest_sha256,
            "runner_schema": self.runner_schema,
            "runner_executable_sha256": self.runner_executable_sha256,
            "receipt_sha256": self.receipt_sha256,
            "normalized_sha256": self.normalized_sha256,
        }


class _MachineReceiptTrust:
    __slots__ = ("_receipt_ref",)

    def __init__(self, receipt: MachineReceipt, *, token: object) -> None:
        if token is not _MACHINE_RECEIPT_TRUST_TOKEN:
            raise TypeError("invalid machine receipt trust token")
        self._receipt_ref = weakref.ref(receipt)

    def belongs_to(self, receipt: MachineReceipt) -> bool:
        return self._receipt_ref() is receipt


class _NativeAcceptanceTrust:
    __slots__ = ("_acceptance_ref",)

    def __init__(self, acceptance: NativeAcceptance, *, token: object) -> None:
        if token is not _NATIVE_ACCEPTANCE_TRUST_TOKEN:
            raise TypeError("invalid native acceptance trust token")
        self._acceptance_ref = weakref.ref(acceptance)

    def belongs_to(self, acceptance: NativeAcceptance) -> bool:
        return self._acceptance_ref() is acceptance


@dataclass(frozen=True)
class _OwnerCase:
    artifact_id: str
    change_decisions: tuple[Mapping[str, object], ...]
    intent_judgment: str
    question_coverage: tuple[Mapping[str, str], ...]
    clearer_due_to_answered_question: bool
    approved_output_sha256: str | None
    approved_proposal_sha256: str | None
    approved_decision_set_sha256: str | None
    approved_decision_file_sha256: str | None


def _absolute_without_resolving(path: Path) -> Path:
    candidate = Path(path)
    if candidate.is_absolute():
        return candidate
    canonical_repo = Path(os.path.realpath(REPO))
    return canonical_repo / candidate


def _reject_symlink_components(path: Path, *, field: str) -> Path:
    """Reject direct and parent symlinks before resolving an external path."""
    candidate = _absolute_without_resolving(path)
    for ancestor in candidate.parents:
        try:
            if ancestor.is_symlink():
                raise RevisionEvaluationError(f"{field} must not use a symlink path")
        except OSError as error:
            raise RevisionEvaluationError(f"{field} path is unavailable") from error
    try:
        if candidate.is_symlink():
            raise RevisionEvaluationError(f"{field} must not use a symlink path")
    except OSError as error:
        raise RevisionEvaluationError(f"{field} path is unavailable") from error
    return candidate


def _external_path(path: Path, corpus_root: Path, *, field: str) -> Path:
    candidate = _reject_symlink_components(path, field=field)
    try:
        resolved = candidate.resolve(strict=False)
    except OSError as error:
        raise RevisionEvaluationError(f"{field} path is unavailable") from error
    if evaluation.is_within(resolved, corpus_root):
        raise RevisionEvaluationError(f"{field} must remain outside the immutable corpus")
    return candidate


def _mapping(value: object, *, field: str) -> Mapping[str, object]:
    if not isinstance(value, Mapping) or not all(isinstance(key, str) for key in value):
        raise RevisionEvaluationError(f"{field} must be an object with string keys")
    return value


def _exact_keys(value: Mapping[str, object], expected: frozenset[str], *, field: str) -> None:
    if set(value) != expected:
        raise RevisionEvaluationError(f"{field} has an invalid schema")


def _safe_sha256(value: object, *, field: str) -> str:
    if not isinstance(value, str) or SHA256_PATTERN.fullmatch(value) is None:
        raise RevisionEvaluationError(f"{field} must be a lowercase SHA-256 digest")
    return value


def _safe_nonempty_sha256(value: object, *, field: str) -> str:
    digest = _safe_sha256(value, field=field)
    if digest == "0" * 64:
        raise RevisionEvaluationError(f"{field} must not be an all-zero digest")
    return digest


def _safe_count(value: object, *, field: str) -> int:
    if not isinstance(value, int) or isinstance(value, bool) or value < 0:
        raise RevisionEvaluationError(f"{field} must be a non-negative integer")
    return value


def _safe_id(value: object, *, field: str) -> str:
    if not isinstance(value, str) or STABLE_ID_PATTERN.fullmatch(value) is None:
        raise RevisionEvaluationError(f"{field} must be a normalized stable identifier")
    return value


def _natural_id_key(value: str) -> tuple[tuple[int, object], ...]:
    return tuple(
        (1, int(part)) if part.isdigit() else (0, part)
        for part in re.split(r"([0-9]+)", value)
        if part
    )


def _owner_change_id(value: object, *, artifact_id: str, expected: set[str]) -> str:
    if isinstance(value, int) and not isinstance(value, bool) and value >= 0:
        candidate = f"{artifact_id}-CH-{value + 1:02d}"
        if candidate in expected:
            return candidate
    return _safe_id(value, field="owner change_id")


def _safe_id_list(value: object, *, field: str) -> tuple[str, ...]:
    if not isinstance(value, list):
        raise RevisionEvaluationError(f"{field} must be a list")
    result = tuple(_safe_id(item, field=f"{field} item") for item in value)
    if len(result) != len(set(result)) or list(result) != sorted(result):
        raise RevisionEvaluationError(f"{field} must be sorted and duplicate-free")
    return result


def _safe_bool(value: object, *, field: str) -> bool:
    if not isinstance(value, bool):
        raise RevisionEvaluationError(f"{field} must be a boolean")
    return value


def _owner_output_binding(
    value: Mapping[str, object],
    machine_case: _MachineCase,
    *,
    field: str,
) -> tuple[str | None, str | None, str | None, str | None]:
    approved = machine_case.extra_facts.get("approved_output")
    if isinstance(approved, Mapping) and approved.get("status") == "composed":
        expected = {
            "approved_output_sha256": approved["result_sha256"],
            "approved_proposal_sha256": approved["proposal_sha256"],
            "approved_decision_set_sha256": approved["decision_set_sha256"],
            "approved_decision_file_sha256": approved["decision_file_sha256"],
        }
    else:
        expected = {name: None for name in _APPROVED_OUTPUT_FIELDS}
    normalized: list[str | None] = []
    for name in _APPROVED_OUTPUT_FIELDS:
        actual = value[name]
        expected_value = expected[name]
        if expected_value is None:
            if actual is not None:
                raise RevisionEvaluationError(f"{field}.{name} does not match the approved output")
            normalized.append(None)
            continue
        normalized_value = _safe_nonempty_sha256(actual, field=f"{field}.{name}")
        if normalized_value != expected_value:
            raise RevisionEvaluationError(f"{field}.{name} does not match the approved output")
        normalized.append(normalized_value)
    return normalized[0], normalized[1], normalized[2], normalized[3]


def _safe_timestamp(value: object) -> str:
    if not isinstance(value, str) or TIMESTAMP_PATTERN.fullmatch(value) is None:
        raise RevisionEvaluationError("created_at must be an RFC 3339 timestamp")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as error:
        raise RevisionEvaluationError("created_at must be an RFC 3339 timestamp") from error
    if parsed.tzinfo is None:
        raise RevisionEvaluationError("created_at must be an RFC 3339 timestamp")
    return value


def _created_at(value: str | None) -> str:
    if value is None:
        return datetime.now(UTC).replace(microsecond=0).isoformat().replace("+00:00", "Z")
    return _safe_timestamp(value)


def _safe_reason(value: object) -> str:
    if not isinstance(value, str) or REASON_PATTERN.fullmatch(value) is None:
        raise RevisionEvaluationError("evaluation reason must be a stable metadata token")
    return value


def _reject_forbidden_content(value: object, *, field: str) -> None:
    """Reject text/path/credential-shaped content before normalization."""

    def visit(item: object, location: str, depth: int) -> None:
        if depth > MAX_METADATA_NESTING_DEPTH:
            raise RevisionEvaluationError(f"{field} exceeds the metadata nesting limit")
        if isinstance(item, Mapping):
            for key, nested in item.items():
                key_text = str(key)
                lowered = key_text.lower()
                if lowered in _FORBIDDEN_KEYS or (
                    lowered.endswith("_text") and isinstance(nested, str)
                ):
                    raise RevisionEvaluationError(
                        f"{field} must be metadata-only; forbidden field {key_text!r}"
                    )
                visit(nested, f"{location}.{key_text}", depth + 1)
        elif isinstance(item, list):
            for index, nested in enumerate(item):
                visit(nested, f"{location}[{index}]", depth + 1)
        elif isinstance(item, str):
            lowered = item.lower()
            if (
                "://" in item
                or item.startswith(("/", "\\"))
                or re.fullmatch(r"[a-z]:[\\/].*", item, re.I) is not None
                or lowered.startswith(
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
                or item.startswith(("AIza", "AKIA"))
            ):
                raise RevisionEvaluationError(
                    f"{field} must not contain paths, URLs, or credentials"
                )

    try:
        visit(value, field, 0)
    except RecursionError as error:
        raise RevisionEvaluationError(f"{field} exceeds the metadata nesting limit") from error


def _reject_machine_ui_claims(value: object, *, field: str) -> None:
    def visit(item: object) -> None:
        if isinstance(item, Mapping):
            for key, nested in item.items():
                lowered = str(key).lower()
                if any(token in lowered for token in _MACHINE_UI_CLAIM_TOKENS):
                    raise RevisionEvaluationError(f"{field} contains a forbidden machine UI claim")
                visit(nested)
        elif isinstance(item, list):
            for nested in item:
                visit(nested)

    visit(value)


def _owner_annotations_sha256(verification: evaluation.ManifestVerification) -> str:
    target = f"{CORPUS_RELATIVE.as_posix()}/OWNER-ANNOTATIONS.md"
    for entry in verification.entries:
        if entry.path == target:
            return entry.sha256
    raise RevisionEvaluationError("fresh manifest does not cover OWNER-ANNOTATIONS.md")


def canonical_registry_digest(payload: Mapping[str, object]) -> str:
    """Return the canonical digest used as the external registry anchor."""
    return hashlib.sha256(
        json.dumps(dict(payload), sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode(
            "utf-8"
        )
    ).hexdigest()


def diff_receipt_digest(receipt: Mapping[str, object]) -> str:
    """Hash only stable, content-free fields of one local diff hunk."""
    try:
        normalized = {key: receipt[key] for key in _DIFF_RECEIPT_DIGEST_FIELDS}
    except KeyError as error:
        raise RevisionEvaluationError("local diff hunk receipt is incomplete") from error
    return canonical_registry_digest(normalized)


def _json_load(path: Path) -> tuple[object, str]:
    try:
        raw = path.read_bytes()
    except OSError as error:
        raise RevisionEvaluationError(f"could not read {path.name}") from error
    if len(raw) > MAX_EXTERNAL_JSON_BYTES:
        raise RevisionEvaluationError(f"{path.name} exceeds the JSON input bound")

    def reject_duplicate_keys(pairs: list[tuple[str, object]]) -> dict[str, object]:
        value: dict[str, object] = {}
        for key, nested in pairs:
            if key in value:
                raise RevisionEvaluationError(f"{path.name} contains duplicate JSON keys")
            value[key] = nested
        return value

    def reject_constant(_value: str) -> object:
        raise RevisionEvaluationError(f"{path.name} contains a non-standard JSON number")

    def parse_int(value: str) -> int:
        digits = value[1:] if value.startswith("-") else value
        if len(digits) > MAX_JSON_INTEGER_DIGITS:
            raise ValueError("JSON integer exceeds the input bound")
        return int(value)

    try:
        value = json.loads(
            raw.decode("utf-8"),
            object_pairs_hook=reject_duplicate_keys,
            parse_constant=reject_constant,
            parse_int=parse_int,
        )
    except RevisionEvaluationError:
        raise
    except (UnicodeDecodeError, json.JSONDecodeError, ValueError, RecursionError) as error:
        raise RevisionEvaluationError(f"{path.name} is not valid UTF-8 JSON") from error
    return value, hashlib.sha256(raw).hexdigest()


def _fresh_verification(
    verification: evaluation.ManifestVerification | None,
) -> evaluation.ManifestVerification:
    root = REPO if verification is None else verification.root
    try:
        return evaluation.verify_manifest(root)
    except evaluation.EvaluationError as error:
        raise RevisionEvaluationError("approved evaluation corpus verification failed") from error


def _expected_artifact_ids(verification: evaluation.ManifestVerification) -> tuple[str, ...]:
    return tuple(artifact.artifact_id for artifact in verification.artifacts)


def _case_mapping(
    value: object, *, field: str, expected_ids: Sequence[str]
) -> dict[str, Mapping[str, object]]:
    mapping = _mapping(value, field=field)
    if set(mapping) != set(expected_ids):
        raise RevisionEvaluationError(f"{field} must contain every artifact exactly once")
    return {
        artifact_id: _mapping(mapping[artifact_id], field=f"{field}.{artifact_id}")
        for artifact_id in expected_ids
    }


def _result_extra_key(name: str) -> str:
    return "machine_question_coverage" if name == "question_coverage" else name
