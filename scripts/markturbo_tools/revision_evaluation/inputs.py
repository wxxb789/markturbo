"""Eligibility registry, native acceptance, and owner input loaders for Goal 07."""

from __future__ import annotations

from collections.abc import Mapping
from pathlib import Path

from .. import evaluation
from ..native import goal07 as native_goal07
from .schema import (
    CORPUS_RELATIVE,
    NATIVE_ACCEPTANCE_SCHEMA,
    NATIVE_ACCEPTANCE_SCHEMA_VERSION,
    REGISTRY_SCHEMA,
    REPO,
    EligibilityCase,
    EligibilityRegistry,
    NativeAcceptance,
    OwnerInputRequired,
    RevisionEvaluationError,
    _NATIVE_ACCEPTANCE_TRUST_TOKEN,
    _REGISTRY_CASE_KEYS,
    _REGISTRY_KEYS,
    _NativeAcceptanceTrust,
    _exact_keys,
    _expected_artifact_ids,
    _external_path,
    _fresh_verification,
    _json_load,
    _mapping,
    _owner_annotations_sha256,
    _reject_forbidden_content,
    _safe_bool,
    _safe_id,
    _safe_id_list,
    _safe_nonempty_sha256,
    _safe_sha256,
    canonical_registry_digest,
)


def _registry_from_payload(
    value: object,
    verification: evaluation.ManifestVerification,
    *,
    approved_registry_sha256: str,
) -> EligibilityRegistry:
    _reject_forbidden_content(value, field="eligibility registry")
    payload = _mapping(value, field="eligibility registry")
    _exact_keys(payload, _REGISTRY_KEYS, field="eligibility registry")
    if payload["schema"] != REGISTRY_SCHEMA:
        raise RevisionEvaluationError("eligibility registry schema is invalid")
    if payload["corpus_version"] != verification.corpus_version:
        raise RevisionEvaluationError("eligibility registry corpus version is invalid")
    if payload["manifest_sha256"] != verification.manifest_sha256:
        raise RevisionEvaluationError("eligibility registry manifest digest is invalid")
    owner_annotations_sha256 = _safe_sha256(
        payload["owner_annotations_sha256"],
        field="eligibility registry.owner_annotations_sha256",
    )
    if owner_annotations_sha256 != _owner_annotations_sha256(verification):
        raise RevisionEvaluationError("eligibility registry annotation digest is invalid")
    raw_cases = payload["cases"]
    if not isinstance(raw_cases, list):
        raise RevisionEvaluationError("eligibility registry cases must be a list")
    expected_ids = _expected_artifact_ids(verification)
    if len(raw_cases) != len(expected_ids):
        raise RevisionEvaluationError("eligibility registry must cover every corpus artifact")
    cases: list[EligibilityCase] = []
    seen: set[str] = set()
    for raw_case in raw_cases:
        case = _mapping(raw_case, field="eligibility registry case")
        _exact_keys(case, _REGISTRY_CASE_KEYS, field="eligibility registry case")
        artifact_id = _safe_id(case["artifact_id"], field="eligibility registry.artifact_id")
        if artifact_id not in expected_ids or artifact_id in seen:
            raise RevisionEvaluationError(
                "eligibility registry artifact IDs must match the corpus exactly"
            )
        seen.add(artifact_id)
        cases.append(
            EligibilityCase(
                artifact_id=artifact_id,
                eligible=_safe_bool(
                    case["eligible"], field=f"eligibility registry.{artifact_id}.eligible"
                ),
                material_question_ids=_safe_id_list(
                    case["material_question_ids"],
                    field=f"eligibility registry.{artifact_id}.material_question_ids",
                ),
                intent_violating_change_ids=_safe_id_list(
                    case["intent_violating_change_ids"],
                    field=f"eligibility registry.{artifact_id}.intent_violating_change_ids",
                ),
            )
        )
    if set(seen) != set(expected_ids):
        raise RevisionEvaluationError("eligibility registry is missing an artifact")
    ordered = tuple(sorted(cases, key=lambda case: expected_ids.index(case.artifact_id)))
    normalized_payload = {
        "schema": REGISTRY_SCHEMA,
        "corpus_version": verification.corpus_version,
        "manifest_sha256": verification.manifest_sha256,
        "owner_annotations_sha256": owner_annotations_sha256,
        "cases": [case.evidence() for case in ordered],
    }
    approved_registry_sha256 = _safe_nonempty_sha256(
        approved_registry_sha256, field="approved_registry_sha256"
    )
    registry_sha256 = canonical_registry_digest(normalized_payload)
    if registry_sha256 != approved_registry_sha256:
        raise RevisionEvaluationError(
            "eligibility registry digest does not match its external trust anchor"
        )
    return EligibilityRegistry(
        schema=REGISTRY_SCHEMA,
        corpus_version=verification.corpus_version,
        manifest_sha256=verification.manifest_sha256,
        owner_annotations_sha256=owner_annotations_sha256,
        registry_sha256=registry_sha256,
        cases=ordered,
    )


def load_eligibility_registry(
    path: Path,
    verification: evaluation.ManifestVerification,
    *,
    approved_registry_sha256: str,
) -> EligibilityRegistry:
    """Load owner-approved eligibility from outside the immutable corpus."""
    fresh = _fresh_verification(verification)
    corpus_root = (fresh.root / CORPUS_RELATIVE).resolve()
    path = _external_path(path, corpus_root, field="eligibility registry")
    if not path.is_file():
        raise RevisionEvaluationError("eligibility registry must be an external regular file")
    value, _ = _json_load(path)
    return _registry_from_payload(value, fresh, approved_registry_sha256=approved_registry_sha256)


def load_native_acceptance(
    path: Path,
    *,
    approved_native_evidence_sha256: str,
    approved_native_executable_sha256: str,
    root: Path = REPO,
) -> NativeAcceptance:
    """Bind an external native Goal 07 PASS evidence file without copying it."""
    corpus_root = (Path(root).resolve() / CORPUS_RELATIVE).resolve()
    path = _external_path(path, corpus_root, field="native acceptance evidence")
    if not path.is_file():
        raise RevisionEvaluationError("native acceptance evidence must be an external regular file")
    approved_native_evidence_sha256 = _safe_nonempty_sha256(
        approved_native_evidence_sha256, field="approved_native_evidence_sha256"
    )
    approved_native_executable_sha256 = _safe_nonempty_sha256(
        approved_native_executable_sha256, field="approved_native_executable_sha256"
    )
    value, raw_sha256 = _json_load(path)
    if raw_sha256 != approved_native_evidence_sha256:
        raise RevisionEvaluationError(
            "native acceptance raw digest does not match its external anchor"
        )
    _reject_forbidden_content(value, field="native acceptance evidence")
    payload = _mapping(value, field="native acceptance evidence")
    version = payload.get("schema_version")
    if (
        payload.get("schema") != NATIVE_ACCEPTANCE_SCHEMA
        or type(version) is not int
        or version != NATIVE_ACCEPTANCE_SCHEMA_VERSION
    ):
        raise RevisionEvaluationError("native acceptance evidence schema is invalid")
    if payload.get("status") != "PASS":
        raise RevisionEvaluationError("native acceptance evidence must have PASS status")
    try:
        native_goal07.validate_evidence(dict(payload))
    except (KeyError, TypeError, ValueError, RecursionError) as error:
        raise RevisionEvaluationError(
            "native acceptance evidence failed full harness validation"
        ) from error
    executable = payload["executable"]
    actual = executable["sha256"]  # type: ignore[index]
    if (
        executable["expected_sha256"] != approved_native_executable_sha256  # type: ignore[index]
        or actual != approved_native_executable_sha256
        or executable["copied_sha256"] != approved_native_executable_sha256  # type: ignore[index]
    ):
        raise RevisionEvaluationError(
            "native executable digest does not match its external anchor"
        )
    acceptance = NativeAcceptance(raw_sha256=raw_sha256, executable_sha256=actual)
    object.__setattr__(
        acceptance,
        "trust_token",
        _NativeAcceptanceTrust(acceptance, token=_NATIVE_ACCEPTANCE_TRUST_TOKEN),
    )
    return acceptance


def load_owner_inputs(
    directory: Path,
    verification: evaluation.ManifestVerification | None = None,
) -> dict[str, Mapping[str, object]]:
    """Load one metadata-only `<artifact-id>.json` file for every artifact."""
    fresh = _fresh_verification(verification)
    corpus_root = (fresh.root / CORPUS_RELATIVE).resolve()
    try:
        directory = _external_path(directory, corpus_root, field="owner input directory")
    except RevisionEvaluationError as error:
        raise OwnerInputRequired("owner input directory is unavailable") from error
    if not directory.is_dir():
        raise OwnerInputRequired("owner input directory is unavailable")
    result: dict[str, Mapping[str, object]] = {}
    for artifact_id in _expected_artifact_ids(fresh):
        try:
            path = _external_path(
                directory / f"{artifact_id}.json",
                corpus_root,
                field=f"owner input {artifact_id}",
            )
        except RevisionEvaluationError as error:
            raise OwnerInputRequired(f"owner input {artifact_id}.json is unavailable") from error
        if not path.is_file():
            raise OwnerInputRequired(f"owner input {artifact_id}.json is missing")
        value, _ = _json_load(path)
        _reject_forbidden_content(value, field=f"owner input {artifact_id}")
        result[artifact_id] = _mapping(value, field=f"owner input {artifact_id}")
    return result


def _ensure_registry(
    registry: EligibilityRegistry,
    verification: evaluation.ManifestVerification,
    *,
    approved_registry_sha256: str,
) -> EligibilityRegistry:
    if not isinstance(registry, EligibilityRegistry):
        raise RevisionEvaluationError("eligibility registry has an invalid type")
    payload = {
        "schema": registry.schema,
        "corpus_version": registry.corpus_version,
        "manifest_sha256": registry.manifest_sha256,
        "owner_annotations_sha256": registry.owner_annotations_sha256,
        "cases": [case.evidence() for case in registry.cases],
    }
    return _registry_from_payload(
        payload,
        _fresh_verification(verification),
        approved_registry_sha256=approved_registry_sha256,
    )


def _ensure_native_acceptance(
    native: NativeAcceptance,
    *,
    approved_native_evidence_sha256: str,
    approved_native_executable_sha256: str,
) -> NativeAcceptance:
    if (
        not isinstance(native, NativeAcceptance)
        or not isinstance(native.trust_token, _NativeAcceptanceTrust)
        or not native.trust_token.belongs_to(native)
        or native.status != "PASS"
        or native.schema != NATIVE_ACCEPTANCE_SCHEMA
    ):
        raise RevisionEvaluationError("native acceptance must be a validated PASS receipt")
    if native.raw_sha256 != _safe_nonempty_sha256(
        approved_native_evidence_sha256, field="approved_native_evidence_sha256"
    ) or native.executable_sha256 != _safe_nonempty_sha256(
        approved_native_executable_sha256, field="approved_native_executable_sha256"
    ):
        raise RevisionEvaluationError("native acceptance external anchors do not match")
    return native
