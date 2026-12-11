"""Scaffold/record assembly, validation, and create-new persistence for Goal 07."""

from __future__ import annotations

import json
import os
from collections.abc import Mapping, Sequence
from pathlib import Path

from .. import evaluation
from .inputs import (
    _ensure_native_acceptance,
    _ensure_registry,
    _registry_from_payload,
)
from .machine import (
    _ensure_machine_receipt,
    _machine_case_payload,
    _validate_reject_all,
)
from .schema import (
    CORPUS_RELATIVE,
    EVIDENCE_SCHEMA,
    EXPECTED_ARTIFACT_COUNT,
    REPO,
    REVISION_CONTRACT,
    EligibilityCase,
    EligibilityRegistry,
    MachineReceipt,
    NativeAcceptance,
    OwnerInputRequired,
    RevisionEvaluationError,
    _APPROVED_OUTPUT_FIELDS,
    _MACHINE_CASE_IDENTITY_FIELDS,
    _MACHINE_CHANGE_KEYS,
    _OWNER_DECISION_KEYS,
    _OWNER_KEYS,
    _QUESTION_COVERAGE_KEYS,
    _REGISTRY_KEYS,
    _MachineCase,
    _OwnerCase,
    _copy,
    _created_at,
    _exact_keys,
    _expected_artifact_ids,
    _external_path,
    _fresh_verification,
    _mapping,
    _owner_annotations_sha256,
    _owner_change_id,
    _owner_output_binding,
    _reject_forbidden_content,
    _reject_symlink_components,
    _result_extra_key,
    _safe_bool,
    _safe_count,
    _safe_id,
    _safe_reason,
    _safe_sha256,
    _safe_timestamp,
    canonical_registry_digest,
)


_SCAFFOLD_RESULT_KEYS = frozenset(
    {
        "artifact_id",
        "status",
        "eligible",
        *_MACHINE_CASE_IDENTITY_FIELDS,
        "changes",
        "answered_material_question_ids",
        "machine_represented_question_ids",
        "machine_intentionally_omitted_question_ids",
        "question_coverage",
        "intent_judgment",
        "clearer_due_to_answered_question",
        "reject_all",
    }
)
_RECORDED_RESULT_KEYS = _SCAFFOLD_RESULT_KEYS | frozenset(_APPROVED_OUTPUT_FIELDS)
_RECORDED_EVALUATION_KEYS = frozenset(
    {
        "status",
        "all_cases_satisfied",
        "eligible_case_count",
        "intent_preserved_count",
        "question_coverage_complete_count",
        "local_diff_verified_count",
        "reject_all_verified_count",
        "clearer_due_to_answered_question_count",
        "contract_reference",
    }
)


def _scaffold_result(
    artifact_id: str,
    *,
    registry: EligibilityRegistry | None,
    machine: _MachineCase | None,
) -> dict[str, object]:
    result: dict[str, object] = {
        "artifact_id": artifact_id,
        "status": "awaiting_owner_input",
        "eligible": None if registry is None else registry.by_artifact()[artifact_id].eligible,
        **{
            field: None if machine is None else getattr(machine, field)
            for field in _MACHINE_CASE_IDENTITY_FIELDS
        },
        "changes": [],
        "answered_material_question_ids": (
            [] if machine is None else list(machine.answered_material_question_ids)
        ),
        "machine_represented_question_ids": (
            [] if machine is None else list(machine.represented_question_ids)
        ),
        "machine_intentionally_omitted_question_ids": (
            [] if machine is None else list(machine.intentionally_omitted_question_ids)
        ),
        "question_coverage": [],
        "intent_judgment": None,
        "clearer_due_to_answered_question": None,
        "reject_all": None,
    }
    if machine is not None:
        result.update(
            {_result_extra_key(str(key)): _copy(value) for key, value in machine.extra_facts.items()}
        )
    return result


def scaffold_evidence(
    verification: evaluation.ManifestVerification | None = None,
    *,
    registry: EligibilityRegistry | None = None,
    machine_receipt: MachineReceipt | None = None,
    native_acceptance: NativeAcceptance | None = None,
    approved_registry_sha256: str | None = None,
    approved_machine_receipt_sha256: str | None = None,
    approved_runner_executable_sha256: str | None = None,
    approved_native_evidence_sha256: str | None = None,
    approved_native_executable_sha256: str | None = None,
    created_at: str | None = None,
    reason: str = "owner_local_revision_inputs_required",
) -> dict[str, object]:
    """Build a fail-closed scaffold without inventing owner judgments."""
    fresh = _fresh_verification(verification)
    checked_registry: EligibilityRegistry | None = None
    checked_machine: MachineReceipt | None = None
    machine_cases: dict[str, _MachineCase] | None = None
    if registry is not None:
        if approved_registry_sha256 is None:
            raise RevisionEvaluationError("scaffold registry requires an external registry anchor")
        checked_registry = _ensure_registry(
            registry, fresh, approved_registry_sha256=approved_registry_sha256
        )
        if machine_receipt is not None:
            if approved_machine_receipt_sha256 is None or approved_runner_executable_sha256 is None:
                raise RevisionEvaluationError("scaffold machine receipt requires both external anchors")
            checked_machine, machine_cases = _ensure_machine_receipt(
                machine_receipt,
                fresh,
                checked_registry,
                approved_machine_receipt_sha256=approved_machine_receipt_sha256,
                approved_runner_executable_sha256=approved_runner_executable_sha256,
            )
    elif machine_receipt is not None or native_acceptance is not None:
        raise RevisionEvaluationError("scaffold machine/native facts require an eligibility registry")
    if native_acceptance is not None:
        if approved_native_evidence_sha256 is None or approved_native_executable_sha256 is None:
            raise RevisionEvaluationError(
                "scaffold native acceptance requires both external anchors"
            )
        _ensure_native_acceptance(
            native_acceptance,
            approved_native_evidence_sha256=approved_native_evidence_sha256,
            approved_native_executable_sha256=approved_native_executable_sha256,
        )
    evidence: dict[str, object] = {
        "schema": EVIDENCE_SCHEMA,
        "created_at": _created_at(created_at),
        "corpus": _corpus_evidence(fresh),
        "registry": None if checked_registry is None else checked_registry.evidence(),
        "machine_receipt": None if checked_machine is None else checked_machine.evidence(),
        "native_acceptance": None if native_acceptance is None else native_acceptance.evidence(),
        "results": [
            _scaffold_result(
                artifact_id,
                registry=checked_registry,
                machine=None if machine_cases is None else machine_cases[artifact_id],
            )
            for artifact_id in _expected_artifact_ids(fresh)
        ],
        "evaluation": {
            "status": "not_evaluated",
            "all_cases_satisfied": False,
            "reason": _safe_reason(reason),
        },
    }
    validate_evidence(
        evidence,
        verification=fresh,
        approved_registry_sha256=approved_registry_sha256,
        machine_receipt=checked_machine,
        approved_machine_receipt_sha256=approved_machine_receipt_sha256,
        approved_runner_executable_sha256=approved_runner_executable_sha256,
        native_acceptance=native_acceptance,
        approved_native_evidence_sha256=approved_native_evidence_sha256,
        approved_native_executable_sha256=approved_native_executable_sha256,
    )
    return evidence


def _validate_owner_inputs(
    value: Mapping[str, Mapping[str, object]],
    verification: evaluation.ManifestVerification,
    registry: EligibilityRegistry,
    machine: Mapping[str, _MachineCase],
) -> dict[str, _OwnerCase]:
    expected_ids = _expected_artifact_ids(verification)
    if set(value) != set(expected_ids):
        raise OwnerInputRequired("owner inputs must cover every corpus artifact")
    result: dict[str, _OwnerCase] = {}
    for artifact_id in expected_ids:
        raw = _mapping(value[artifact_id], field=f"owner case {artifact_id}")
        _reject_forbidden_content(raw, field=f"owner case {artifact_id}")
        _exact_keys(raw, _OWNER_KEYS, field=f"owner case {artifact_id}")
        if raw["artifact_id"] != artifact_id:
            raise RevisionEvaluationError("owner artifact_id does not match its file name")
        raw_decisions = raw["change_decisions"]
        if not isinstance(raw_decisions, list):
            raise RevisionEvaluationError("owner change_decisions must be a list")
        expected_changes = {str(change["change_id"]) for change in machine[artifact_id].changes}
        decisions: list[Mapping[str, object]] = []
        seen_decisions: set[str] = set()
        for raw_decision in raw_decisions:
            decision = _mapping(raw_decision, field=f"owner case {artifact_id}.change_decision")
            _exact_keys(
                decision,
                _OWNER_DECISION_KEYS,
                field=f"owner case {artifact_id}.change_decision",
            )
            change_id = _owner_change_id(
                decision["change_id"], artifact_id=artifact_id, expected=expected_changes
            )
            if change_id in seen_decisions or change_id not in expected_changes:
                raise RevisionEvaluationError(
                    "owner ChangeId decisions must match machine groups exactly"
                )
            seen_decisions.add(change_id)
            decision_value = decision["decision"]
            if not isinstance(decision_value, str) or decision_value not in {"accept", "reject"}:
                raise RevisionEvaluationError("owner ChangeId decision must be accept or reject")
            decisions.append({"change_id": change_id, "decision": decision_value})
        if seen_decisions != expected_changes or [str(item["change_id"]) for item in decisions] != sorted(
            seen_decisions
        ):
            raise RevisionEvaluationError(
                "owner ChangeId decisions must cover every group exactly once"
            )
        intent_judgment = raw["intent_judgment"]
        if not isinstance(intent_judgment, str) or intent_judgment not in {
            "preserved",
            "violated",
            "not_judged",
        }:
            raise RevisionEvaluationError("owner intent_judgment is invalid")
        raw_coverage = raw["question_coverage"]
        if not isinstance(raw_coverage, list):
            raise RevisionEvaluationError("owner question_coverage must be a list")
        answered = set(machine[artifact_id].answered_material_question_ids)
        represented = set(machine[artifact_id].represented_question_ids)
        omitted = set(machine[artifact_id].intentionally_omitted_question_ids)
        coverage: list[Mapping[str, str]] = []
        seen_questions: set[str] = set()
        for raw_item in raw_coverage:
            item = _mapping(raw_item, field=f"owner case {artifact_id}.question_coverage")
            _exact_keys(
                item,
                _QUESTION_COVERAGE_KEYS,
                field=f"owner case {artifact_id}.question_coverage",
            )
            question_id = _safe_id(item["question_id"], field="owner question_id")
            if question_id in seen_questions or question_id not in answered:
                raise RevisionEvaluationError(
                    "owner question coverage must match answered questions"
                )
            status = item["status"]
            if not isinstance(status, str) or status not in {
                "represented",
                "intentionally_omitted",
            }:
                raise RevisionEvaluationError("owner question coverage status is invalid")
            expected_status = "represented" if question_id in represented else "intentionally_omitted"
            if status != expected_status or question_id not in represented | omitted:
                raise RevisionEvaluationError("owner question coverage contradicts machine facts")
            seen_questions.add(question_id)
            coverage.append({"question_id": question_id, "status": status})
        if seen_questions != answered or [str(item["question_id"]) for item in coverage] != sorted(
            seen_questions
        ):
            raise RevisionEvaluationError(
                "owner question coverage must cover every answered question exactly once"
            )
        clearer = _safe_bool(
            raw["clearer_due_to_answered_question"],
            field=f"owner case {artifact_id}.clearer_due_to_answered_question",
        )
        if clearer and not answered:
            raise RevisionEvaluationError(
                "clearer confirmation requires an answered material question"
            )
        output_binding = _owner_output_binding(
            raw, machine[artifact_id], field=f"owner case {artifact_id}"
        )
        result[artifact_id] = _OwnerCase(
            artifact_id=artifact_id,
            change_decisions=tuple(decisions),
            intent_judgment=intent_judgment,
            question_coverage=tuple(coverage),
            clearer_due_to_answered_question=clearer,
            approved_output_sha256=output_binding[0],
            approved_proposal_sha256=output_binding[1],
            approved_decision_set_sha256=output_binding[2],
            approved_decision_file_sha256=output_binding[3],
        )
    return result


def _machine_case_local_diff_verified(machine: _MachineCase) -> bool:
    return all(
        hunk["local_diff_verified"] is True and hunk["utf8_boundaries_verified"] is True
        for change in machine.changes
        for hunk in change["hunks"]  # type: ignore[index]
    )


def _decision_set_digest(decisions: Sequence[Mapping[str, object]]) -> str:
    normalized: list[dict[str, object]] = []
    for item in decisions:
        change_id = str(item["change_id"])
        suffix = change_id.rsplit("-CH-", 1)
        normalized_id: object = change_id
        if len(suffix) == 2 and suffix[1].isdigit() and int(suffix[1]) > 0:
            normalized_id = int(suffix[1]) - 1
        normalized.append(
            {"change_id": normalized_id, "accepted": str(item["decision"]) == "accept"}
        )
    return canonical_registry_digest({"decisions": normalized})


def _case_satisfied(
    machine: _MachineCase, owner: _OwnerCase, eligibility: EligibilityCase
) -> bool:
    if owner.intent_judgment != "preserved":
        return False
    forbidden = set(eligibility.intent_violating_change_ids)
    decisions = {str(item["change_id"]): str(item["decision"]) for item in owner.change_decisions}
    accepted = {change_id for change_id, decision in decisions.items() if decision == "accept"}
    accepted_with_hunks = {
        str(change["change_id"])
        for change in machine.changes
        if str(change["change_id"]) in accepted and change["hunks"]  # type: ignore[index]
    }
    if owner.clearer_due_to_answered_question and not accepted_with_hunks:
        return False
    for change in machine.changes:
        if decisions[str(change["change_id"])] == "accept" and forbidden.intersection(
            str(item) for item in change["intent_change_ids"]  # type: ignore[index]
        ):
            return False
    if {item["question_id"] for item in owner.question_coverage} != set(
        machine.answered_material_question_ids
    ):
        return False
    approved = machine.extra_facts.get("approved_output")
    if not isinstance(approved, Mapping) or approved.get("status") != "composed":
        return False
    if approved.get("decision_count") != len(owner.change_decisions):
        return False
    if approved.get("decision_set_sha256") != _decision_set_digest(owner.change_decisions):
        return False
    if approved.get("proposal_sha256") != machine.extra_facts.get("proposal_sha256"):
        return False
    return (
        _machine_case_local_diff_verified(machine)
        and machine.reject_all["source_sha256"] == machine.editable_source_sha256
    )


def _recorded_result(
    machine: _MachineCase, owner: _OwnerCase, eligibility: EligibilityCase
) -> dict[str, object]:
    decisions = {str(item["change_id"]): str(item["decision"]) for item in owner.change_decisions}
    result: dict[str, object] = {
        "artifact_id": machine.artifact_id,
        "status": "recorded",
        "eligible": eligibility.eligible,
        **{field: getattr(machine, field) for field in _MACHINE_CASE_IDENTITY_FIELDS},
        "changes": [
            {**_copy(change), "decision": decisions[str(change["change_id"])]}
            for change in machine.changes
        ],
        "answered_material_question_ids": list(machine.answered_material_question_ids),
        "machine_represented_question_ids": list(machine.represented_question_ids),
        "machine_intentionally_omitted_question_ids": list(
            machine.intentionally_omitted_question_ids
        ),
        "question_coverage": [dict(item) for item in owner.question_coverage],
        "intent_judgment": owner.intent_judgment,
        "clearer_due_to_answered_question": owner.clearer_due_to_answered_question,
        "approved_output_sha256": owner.approved_output_sha256,
        "approved_proposal_sha256": owner.approved_proposal_sha256,
        "approved_decision_set_sha256": owner.approved_decision_set_sha256,
        "approved_decision_file_sha256": owner.approved_decision_file_sha256,
        "reject_all": _copy(machine.reject_all),
    }
    result.update(
        {_result_extra_key(str(key)): _copy(value) for key, value in machine.extra_facts.items()}
    )
    return result


def _corpus_evidence(verification: evaluation.ManifestVerification) -> dict[str, object]:
    return {
        "version": verification.corpus_version,
        "manifest_sha256": verification.manifest_sha256,
        "owner_annotations_sha256": _owner_annotations_sha256(verification),
        "artifact_count": len(verification.artifacts),
    }


def _validate_native_output(
    value: object,
    *,
    native_acceptance: NativeAcceptance,
    approved_native_evidence_sha256: str,
    approved_native_executable_sha256: str,
) -> None:
    payload = _mapping(value, field="evidence.native_acceptance")
    _exact_keys(
        payload,
        frozenset({"schema", "status", "raw_sha256", "executable_sha256"}),
        field="evidence.native_acceptance",
    )
    if not isinstance(payload["schema"], str) or not isinstance(payload["status"], str):
        raise RevisionEvaluationError("evidence native acceptance metadata has invalid types")
    actual = NativeAcceptance(
        schema=payload["schema"],
        status=payload["status"],
        raw_sha256=_safe_sha256(
            payload["raw_sha256"], field="evidence.native_acceptance.raw_sha256"
        ),
        executable_sha256=_safe_sha256(
            payload["executable_sha256"],
            field="evidence.native_acceptance.executable_sha256",
        ),
    )
    expected = _ensure_native_acceptance(
        native_acceptance,
        approved_native_evidence_sha256=approved_native_evidence_sha256,
        approved_native_executable_sha256=approved_native_executable_sha256,
    )
    if (
        actual.schema != expected.schema
        or actual.status != expected.status
        or actual.raw_sha256 != expected.raw_sha256
        or actual.executable_sha256 != expected.executable_sha256
    ):
        raise RevisionEvaluationError(
            "evidence native acceptance metadata does not match the external receipt"
        )


def _validate_registry_output(
    value: object,
    verification: evaluation.ManifestVerification,
    *,
    approved_registry_sha256: str,
) -> EligibilityRegistry:
    payload = _mapping(value, field="evidence.registry")
    _exact_keys(
        payload,
        _REGISTRY_KEYS | {"registry_sha256", "owner_approval_required"},
        field="evidence.registry",
    )
    if payload["owner_approval_required"] is not True:
        raise RevisionEvaluationError("evidence registry must retain owner approval")
    embedded = _safe_sha256(
        payload["registry_sha256"], field="evidence.registry.registry_sha256"
    )
    base = {key: payload[key] for key in _REGISTRY_KEYS}
    if embedded != canonical_registry_digest(base):
        raise RevisionEvaluationError("evidence registry digest is inconsistent")
    return _registry_from_payload(
        base, verification, approved_registry_sha256=approved_registry_sha256
    )


def _validate_recorded_result(
    result: object,
    *,
    artifact_id: str,
    registry: EligibilityRegistry,
    machine: _MachineCase,
) -> None:
    result_map = _mapping(result, field=f"evidence result {artifact_id}")
    allowed_result_keys = _RECORDED_RESULT_KEYS | frozenset(
        _result_extra_key(str(key)) for key in machine.extra_facts
    )
    _exact_keys(result_map, allowed_result_keys, field=f"evidence result {artifact_id}")
    if result_map["artifact_id"] != artifact_id or result_map["status"] != "recorded":
        raise RevisionEvaluationError("evidence result identity is invalid")
    expected = _machine_case_payload(machine)
    for field in (
        *_MACHINE_CASE_IDENTITY_FIELDS,
        "answered_material_question_ids",
        "reject_all",
    ):
        if result_map[field] != expected[field]:
            raise RevisionEvaluationError("evidence result machine facts do not match the receipt")
    for field, expected_field in (
        ("machine_represented_question_ids", "represented_question_ids"),
        ("machine_intentionally_omitted_question_ids", "intentionally_omitted_question_ids"),
    ):
        if result_map[field] != expected[expected_field]:
            raise RevisionEvaluationError("evidence result question facts do not match the receipt")
    for field, expected_value in machine.extra_facts.items():
        if result_map[_result_extra_key(str(field))] != _copy(expected_value):
            raise RevisionEvaluationError("evidence result evaluator facts do not match the receipt")
    raw_changes = result_map["changes"]
    if not isinstance(raw_changes, list):
        raise RevisionEvaluationError("evidence result changes must be a list")
    machine_changes = {str(change["change_id"]): change for change in machine.changes}
    seen: set[str] = set()
    for raw_change in raw_changes:
        change = _mapping(raw_change, field=f"evidence result {artifact_id}.change")
        _exact_keys(
            change,
            _MACHINE_CHANGE_KEYS | {"decision"},
            field=f"evidence result {artifact_id}.change",
        )
        change_id = _safe_id(change["change_id"], field="evidence change_id")
        decision_value = change["decision"]
        if (
            change_id in seen
            or change_id not in machine_changes
            or not isinstance(decision_value, str)
            or decision_value not in {"accept", "reject"}
        ):
            raise RevisionEvaluationError("evidence ChangeId decisions are invalid")
        if change["intent_change_ids"] != _copy(
            machine_changes[change_id]["intent_change_ids"]
        ) or change["hunks"] != _copy(machine_changes[change_id]["hunks"]):
            raise RevisionEvaluationError("evidence ChangeId machine facts were altered")
        seen.add(change_id)
    if seen != set(machine_changes):
        raise RevisionEvaluationError("evidence ChangeId decisions are incomplete")
    coverage = result_map["question_coverage"]
    if not isinstance(coverage, list):
        raise RevisionEvaluationError("evidence question_coverage must be a list")
    seen_questions: set[str] = set()
    for raw_item in coverage:
        item = _mapping(raw_item, field="evidence question coverage")
        _exact_keys(item, _QUESTION_COVERAGE_KEYS, field="evidence question coverage")
        question_id = _safe_id(item["question_id"], field="evidence question_id")
        status = item["status"]
        if (
            question_id in seen_questions
            or question_id not in set(machine.answered_material_question_ids)
            or not isinstance(status, str)
            or status not in {"represented", "intentionally_omitted"}
        ):
            raise RevisionEvaluationError("evidence question coverage is invalid")
        expected_status = (
            "represented"
            if question_id in set(machine.represented_question_ids)
            else "intentionally_omitted"
        )
        if status != expected_status:
            raise RevisionEvaluationError("evidence question coverage contradicts machine facts")
        seen_questions.add(question_id)
    if seen_questions != set(machine.answered_material_question_ids):
        raise RevisionEvaluationError("evidence question coverage is incomplete")
    intent_judgment = result_map["intent_judgment"]
    if not isinstance(intent_judgment, str) or intent_judgment not in {
        "preserved",
        "violated",
        "not_judged",
    }:
        raise RevisionEvaluationError("evidence intent judgment is invalid")
    _safe_bool(
        result_map["clearer_due_to_answered_question"],
        field="evidence clearer_due_to_answered_question",
    )
    _owner_output_binding(result_map, machine, field=f"evidence result {artifact_id}")
    _validate_reject_all(result_map["reject_all"], field="evidence reject_all")
    if result_map["eligible"] is not registry.by_artifact()[artifact_id].eligible:
        raise RevisionEvaluationError("evidence eligibility does not match the registry")


def _validate_scaffold_result(
    result: object,
    *,
    artifact_id: str,
    registry: EligibilityRegistry | None,
    machine: _MachineCase | None,
) -> None:
    result_map = _mapping(result, field=f"scaffold result {artifact_id}")
    allowed_result_keys = _SCAFFOLD_RESULT_KEYS | (
        frozenset(_result_extra_key(str(key)) for key in machine.extra_facts)
        if machine is not None
        else frozenset()
    )
    _exact_keys(result_map, allowed_result_keys, field=f"scaffold result {artifact_id}")
    if result_map["artifact_id"] != artifact_id or result_map["status"] != "awaiting_owner_input":
        raise RevisionEvaluationError("scaffold result identity is invalid")
    expected_eligible = None if registry is None else registry.by_artifact()[artifact_id].eligible
    if result_map["eligible"] is not expected_eligible:
        raise RevisionEvaluationError("scaffold eligibility must remain owner-bound")
    if result_map["changes"] != [] or result_map["question_coverage"] != []:
        raise RevisionEvaluationError("scaffold must not contain owner decisions")
    if (
        result_map["intent_judgment"] is not None
        or result_map["clearer_due_to_answered_question"] is not None
    ):
        raise RevisionEvaluationError("scaffold must not contain owner judgments")
    if result_map["reject_all"] is not None:
        raise RevisionEvaluationError("scaffold must not contain reject-all facts")
    if machine is None:
        expected: dict[str, object] = {
            **{field: None for field in _MACHINE_CASE_IDENTITY_FIELDS},
            "answered_material_question_ids": [],
            "machine_represented_question_ids": [],
            "machine_intentionally_omitted_question_ids": [],
        }
    else:
        machine_payload = _machine_case_payload(machine)
        expected = {
            **{field: machine_payload[field] for field in _MACHINE_CASE_IDENTITY_FIELDS},
            "answered_material_question_ids": machine_payload["answered_material_question_ids"],
            "machine_represented_question_ids": machine_payload["represented_question_ids"],
            "machine_intentionally_omitted_question_ids": machine_payload[
                "intentionally_omitted_question_ids"
            ],
        }
        for field, expected_value in machine.extra_facts.items():
            if result_map[_result_extra_key(str(field))] != _copy(expected_value):
                raise RevisionEvaluationError(
                    "scaffold evaluator facts do not match the bound receipt"
                )
    for field, expected_value in expected.items():
        if result_map[field] != expected_value:
            raise RevisionEvaluationError("scaffold machine facts do not match the bound receipt")


def _summarize_recorded_evaluation(
    eligible_ids: Sequence[str],
    machine: Mapping[str, _MachineCase],
    owners: Mapping[str, _OwnerCase],
    registry_by_id: Mapping[str, EligibilityCase],
) -> dict[str, object]:
    case_satisfied = {
        artifact_id: _case_satisfied(
            machine[artifact_id], owners[artifact_id], registry_by_id[artifact_id]
        )
        for artifact_id in eligible_ids
    }
    clearer_count = sum(
        owners[artifact_id].clearer_due_to_answered_question for artifact_id in eligible_ids
    )
    local_count = sum(
        _machine_case_local_diff_verified(machine[artifact_id]) for artifact_id in eligible_ids
    )
    intent_count = sum(
        owners[artifact_id].intent_judgment == "preserved" and case_satisfied[artifact_id]
        for artifact_id in eligible_ids
    )
    question_count = sum(
        {item["question_id"] for item in owners[artifact_id].question_coverage}
        == set(machine[artifact_id].answered_material_question_ids)
        for artifact_id in eligible_ids
    )
    return {
        "status": "recorded",
        "all_cases_satisfied": bool(eligible_ids) and all(case_satisfied.values()) and clearer_count > 0,
        "eligible_case_count": len(eligible_ids),
        "intent_preserved_count": intent_count,
        "question_coverage_complete_count": question_count,
        "local_diff_verified_count": local_count,
        "reject_all_verified_count": len(eligible_ids),
        "clearer_due_to_answered_question_count": clearer_count,
        "contract_reference": REVISION_CONTRACT,
    }


def validate_evidence(
    value: object,
    *,
    verification: evaluation.ManifestVerification | None = None,
    approved_registry_sha256: str | None = None,
    machine_receipt: MachineReceipt | None = None,
    approved_machine_receipt_sha256: str | None = None,
    approved_runner_executable_sha256: str | None = None,
    native_acceptance: NativeAcceptance | None = None,
    approved_native_evidence_sha256: str | None = None,
    approved_native_executable_sha256: str | None = None,
) -> None:
    """Validate a scaffold or recorded v2 evidence object against fresh facts."""
    fresh = _fresh_verification(verification)
    _reject_forbidden_content(value, field="revision evidence")
    evidence = _mapping(value, field="revision evidence")
    required = frozenset(
        {
            "schema",
            "created_at",
            "corpus",
            "registry",
            "machine_receipt",
            "native_acceptance",
            "results",
            "evaluation",
        }
    )
    _exact_keys(evidence, required, field="revision evidence")
    if evidence["schema"] != EVIDENCE_SCHEMA or evidence["corpus"] != _corpus_evidence(fresh):
        raise RevisionEvaluationError("revision evidence schema or corpus identity is invalid")
    _safe_timestamp(evidence["created_at"])
    raw_results = evidence["results"]
    if not isinstance(raw_results, list) or len(raw_results) != EXPECTED_ARTIFACT_COUNT:
        raise RevisionEvaluationError("revision evidence must contain every corpus artifact")
    artifact_ids = _expected_artifact_ids(fresh)
    if [
        item.get("artifact_id") if isinstance(item, Mapping) else None for item in raw_results
    ] != list(artifact_ids):
        raise RevisionEvaluationError("revision evidence results must be in corpus order")
    registry: EligibilityRegistry | None = None
    if evidence["registry"] is not None:
        if approved_registry_sha256 is None:
            raise RevisionEvaluationError("evidence registry requires an external anchor")
        registry = _validate_registry_output(
            evidence["registry"], fresh, approved_registry_sha256=approved_registry_sha256
        )
    elif machine_receipt is not None or native_acceptance is not None:
        raise RevisionEvaluationError("machine/native evidence requires a registry")
    checked_machine: MachineReceipt | None = None
    machine_cases: dict[str, _MachineCase] | None = None
    if evidence["machine_receipt"] is not None:
        if (
            machine_receipt is None
            or registry is None
            or approved_machine_receipt_sha256 is None
            or approved_runner_executable_sha256 is None
        ):
            raise RevisionEvaluationError("evidence machine receipt is not externally bound")
        checked_machine, machine_cases = _ensure_machine_receipt(
            machine_receipt,
            fresh,
            registry,
            approved_machine_receipt_sha256=approved_machine_receipt_sha256,
            approved_runner_executable_sha256=approved_runner_executable_sha256,
        )
        if evidence["machine_receipt"] != checked_machine.evidence():
            raise RevisionEvaluationError(
                "evidence machine receipt metadata does not match the receipt"
            )
    elif machine_receipt is not None:
        raise RevisionEvaluationError("evidence is missing machine receipt metadata")
    checked_native: NativeAcceptance | None = None
    if evidence["native_acceptance"] is not None:
        if (
            native_acceptance is None
            or approved_native_evidence_sha256 is None
            or approved_native_executable_sha256 is None
        ):
            raise RevisionEvaluationError("evidence native acceptance is not externally bound")
        _validate_native_output(
            evidence["native_acceptance"],
            native_acceptance=native_acceptance,
            approved_native_evidence_sha256=approved_native_evidence_sha256,
            approved_native_executable_sha256=approved_native_executable_sha256,
        )
        checked_native = native_acceptance
    elif native_acceptance is not None:
        raise RevisionEvaluationError("evidence is missing native acceptance metadata")
    evaluation_value = _mapping(evidence["evaluation"], field="revision evidence evaluation")
    status = evaluation_value.get("status")
    if status == "not_evaluated":
        _exact_keys(
            evaluation_value,
            frozenset({"status", "all_cases_satisfied", "reason"}),
            field="scaffold evaluation",
        )
        if evaluation_value["all_cases_satisfied"] is not False:
            raise RevisionEvaluationError("scaffold all_cases_satisfied must be false")
        _safe_reason(evaluation_value["reason"])
        for artifact_id, raw_result in zip(artifact_ids, raw_results, strict=True):
            _validate_scaffold_result(
                raw_result,
                artifact_id=artifact_id,
                registry=registry,
                machine=None if machine_cases is None else machine_cases[artifact_id],
            )
        return
    if status != "recorded" or registry is None or machine_cases is None or checked_native is None:
        raise RevisionEvaluationError(
            "recorded evidence requires registry, machine receipt, and native PASS"
        )
    _exact_keys(evaluation_value, _RECORDED_EVALUATION_KEYS, field="recorded evaluation")
    if evaluation_value["contract_reference"] != REVISION_CONTRACT:
        raise RevisionEvaluationError("recorded evaluation contract reference is invalid")
    all_cases_satisfied = _safe_bool(
        evaluation_value["all_cases_satisfied"], field="evaluation.all_cases_satisfied"
    )
    for field in _RECORDED_EVALUATION_KEYS - {"status", "all_cases_satisfied", "contract_reference"}:
        _safe_count(evaluation_value[field], field=f"evaluation.{field}")
    registry_by_id = registry.by_artifact()
    eligible_ids = [artifact_id for artifact_id in artifact_ids if registry_by_id[artifact_id].eligible]
    owners: dict[str, _OwnerCase] = {}
    for artifact_id, raw_result in zip(artifact_ids, raw_results, strict=True):
        _validate_recorded_result(
            raw_result, artifact_id=artifact_id, registry=registry, machine=machine_cases[artifact_id]
        )
        if not registry_by_id[artifact_id].eligible:
            continue
        result_map = _mapping(raw_result, field=f"evidence result {artifact_id}")
        decisions = {
            str(item["change_id"]): str(item["decision"]) for item in result_map["changes"]  # type: ignore[union-attr]
        }
        owners[artifact_id] = _OwnerCase(
            artifact_id=artifact_id,
            change_decisions=tuple(
                {"change_id": key, "decision": decisions[key]} for key in sorted(decisions)
            ),
            intent_judgment=result_map["intent_judgment"],  # type: ignore[arg-type]
            question_coverage=tuple(
                _mapping(item, field="evidence question coverage")
                for item in result_map["question_coverage"]  # type: ignore[arg-type,union-attr]
            ),
            clearer_due_to_answered_question=bool(result_map["clearer_due_to_answered_question"]),
            approved_output_sha256=result_map["approved_output_sha256"],  # type: ignore[arg-type]
            approved_proposal_sha256=result_map["approved_proposal_sha256"],  # type: ignore[arg-type]
            approved_decision_set_sha256=result_map["approved_decision_set_sha256"],  # type: ignore[arg-type]
            approved_decision_file_sha256=result_map["approved_decision_file_sha256"],  # type: ignore[arg-type]
        )
    expected_summary = _summarize_recorded_evaluation(
        eligible_ids, machine_cases, owners, registry_by_id
    )
    for key in _RECORDED_EVALUATION_KEYS - {"status", "all_cases_satisfied", "contract_reference"}:
        if evaluation_value[key] != expected_summary[key]:
            raise RevisionEvaluationError(f"{key} does not match the recorded results")
    if all_cases_satisfied is not expected_summary["all_cases_satisfied"]:
        raise RevisionEvaluationError(
            "all_cases_satisfied does not match the explicit all-cases contract"
        )


def evidence_from_owner_inputs(
    verification: evaluation.ManifestVerification,
    registry: EligibilityRegistry,
    machine_receipt: MachineReceipt,
    owner_cases: Mapping[str, Mapping[str, object]],
    *,
    approved_registry_sha256: str,
    approved_machine_receipt_sha256: str,
    approved_runner_executable_sha256: str,
    native_acceptance: NativeAcceptance,
    approved_native_evidence_sha256: str,
    approved_native_executable_sha256: str,
    created_at: str | None = None,
) -> dict[str, object]:
    """Build and validate a v2 record from owner-local inputs."""
    fresh = _fresh_verification(verification)
    checked_registry = _ensure_registry(
        registry, fresh, approved_registry_sha256=approved_registry_sha256
    )
    checked_machine, machine = _ensure_machine_receipt(
        machine_receipt,
        fresh,
        checked_registry,
        approved_machine_receipt_sha256=approved_machine_receipt_sha256,
        approved_runner_executable_sha256=approved_runner_executable_sha256,
    )
    checked_native = _ensure_native_acceptance(
        native_acceptance,
        approved_native_evidence_sha256=approved_native_evidence_sha256,
        approved_native_executable_sha256=approved_native_executable_sha256,
    )
    owners = _validate_owner_inputs(owner_cases, fresh, checked_registry, machine)
    registry_by_id = checked_registry.by_artifact()
    artifact_ids = _expected_artifact_ids(fresh)
    eligible_ids = [artifact_id for artifact_id in artifact_ids if registry_by_id[artifact_id].eligible]
    evidence: dict[str, object] = {
        "schema": EVIDENCE_SCHEMA,
        "created_at": _created_at(created_at),
        "corpus": _corpus_evidence(fresh),
        "registry": checked_registry.evidence(),
        "machine_receipt": checked_machine.evidence(),
        "native_acceptance": checked_native.evidence(),
        "results": [
            _recorded_result(machine[artifact_id], owners[artifact_id], registry_by_id[artifact_id])
            for artifact_id in artifact_ids
        ],
        "evaluation": _summarize_recorded_evaluation(
            eligible_ids, machine, owners, registry_by_id
        ),
    }
    validate_evidence(
        evidence,
        verification=fresh,
        approved_registry_sha256=approved_registry_sha256,
        machine_receipt=checked_machine,
        approved_machine_receipt_sha256=approved_machine_receipt_sha256,
        approved_runner_executable_sha256=approved_runner_executable_sha256,
        native_acceptance=checked_native,
        approved_native_evidence_sha256=approved_native_evidence_sha256,
        approved_native_executable_sha256=approved_native_executable_sha256,
    )
    return evidence


def write_evidence(
    path: Path,
    evidence: Mapping[str, object],
    *,
    root: Path = REPO,
    **validation_kwargs: object,
) -> None:
    """Write validated evidence using exclusive create-new semantics."""
    root = Path(root).resolve()
    corpus_root = (root / CORPUS_RELATIVE).resolve()
    destination = _external_path(path, corpus_root, field="evidence path")
    if destination.exists() or destination.is_symlink():
        raise RevisionEvaluationError(
            "evidence destination already exists; create-new output is required"
        )
    fresh = _fresh_verification(evaluation.verify_manifest(root))
    validate_evidence(dict(evidence), verification=fresh, **validation_kwargs)
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0)
    payload = json.dumps(dict(evidence), indent=2, sort_keys=True, ensure_ascii=True) + "\n"
    try:
        destination.parent.mkdir(parents=True, exist_ok=True)
        _reject_symlink_components(destination, field="evidence path")
        descriptor = os.open(str(destination), flags, 0o600)
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as stream:
            stream.write(payload)
    except FileExistsError as error:
        raise RevisionEvaluationError(
            "evidence destination already exists; create-new output is required"
        ) from error
    except OSError as error:
        raise RevisionEvaluationError("could not write revision evidence") from error
