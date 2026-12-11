"""Machine receipt loading and case validation for Goal 07 revision evaluation."""

from __future__ import annotations

from collections.abc import Mapping
from pathlib import Path
from types import MappingProxyType

from .. import evaluation
from .schema import (
    CORPUS_RELATIVE,
    EMPTY_SHA256,
    LOCAL_DIFF_RUNNER_SCHEMA,
    MACHINE_RECEIPT_SCHEMA,
    MAX_REVISION_CHANGES,
    MAX_REVISION_HUNKS,
    MAX_REVISION_OUTPUT_BYTES,
    MAX_REVISION_RATIONALE_BYTES,
    MAX_REVISION_REPLACEMENT_BYTES,
    EligibilityRegistry,
    MachineReceipt,
    RevisionEvaluationError,
    _MACHINE_CASE_KEYS,
    _MACHINE_CHANGE_KEYS,
    _MACHINE_EXTRA_KEYS,
    _MACHINE_HUNK_KEYS,
    _MACHINE_RECEIPT_KEYS,
    _MACHINE_RECEIPT_TRUST_TOKEN,
    _REJECT_ALL_KEYS,
    _MachineCase,
    _MachineReceiptTrust,
    _case_mapping,
    _copy,
    _exact_keys,
    _expected_artifact_ids,
    _external_path,
    _freeze,
    _fresh_verification,
    _json_load,
    _mapping,
    _natural_id_key,
    _reject_forbidden_content,
    _reject_machine_ui_claims,
    _safe_bool,
    _safe_count,
    _safe_id,
    _safe_id_list,
    _safe_nonempty_sha256,
    _safe_sha256,
    canonical_registry_digest,
    diff_receipt_digest,
)


def _validate_reject_all(value: object, *, field: str) -> dict[str, object]:
    mapping = _mapping(value, field=field)
    _exact_keys(mapping, _REJECT_ALL_KEYS, field=field)
    normalized: dict[str, object] = {
        "source_sha256": _safe_sha256(mapping["source_sha256"], field=f"{field}.source_sha256"),
        "result_sha256": _safe_sha256(mapping["result_sha256"], field=f"{field}.result_sha256"),
        "source_byte_count": _safe_count(
            mapping["source_byte_count"], field=f"{field}.source_byte_count"
        ),
        "result_byte_count": _safe_count(
            mapping["result_byte_count"], field=f"{field}.result_byte_count"
        ),
    }
    if normalized["source_sha256"] != normalized["result_sha256"]:
        raise RevisionEvaluationError(
            "reject-all result must be byte-identical to the editable source"
        )
    if normalized["source_byte_count"] != normalized["result_byte_count"]:
        raise RevisionEvaluationError("reject-all byte count must remain unchanged")
    return normalized


def _validate_machine_hunk(
    value: object,
    *,
    artifact_id: str,
    editable_source_byte_count: int,
) -> dict[str, object]:
    hunk = _mapping(value, field=f"machine case {artifact_id}.hunk")
    if set(hunk) not in {_MACHINE_HUNK_KEYS, _MACHINE_HUNK_KEYS | {"is_insertion"}}:
        raise RevisionEvaluationError(f"machine case {artifact_id}.hunk has an invalid schema")
    hunk_id = _safe_id(hunk["hunk_id"], field=f"machine case {artifact_id}.hunk_id")
    start = _safe_count(hunk["source_start"], field=f"machine case {artifact_id}.source_start")
    end = _safe_count(hunk["source_end"], field=f"machine case {artifact_id}.source_end")
    if start > end or end > editable_source_byte_count:
        raise RevisionEvaluationError("machine hunk source range is invalid")
    if "is_insertion" in hunk:
        is_insertion = _safe_bool(
            hunk["is_insertion"], field=f"machine case {artifact_id}.is_insertion"
        )
        if is_insertion is not (start == end):
            raise RevisionEvaluationError("machine hunk insertion flag does not match its range")
    replacement_sha256 = _safe_sha256(
        hunk["replacement_sha256"], field=f"machine case {artifact_id}.replacement_sha256"
    )
    replacement_count = _safe_count(
        hunk["replacement_byte_count"],
        field=f"machine case {artifact_id}.replacement_byte_count",
    )
    rationale_sha256 = _safe_sha256(
        hunk["rationale_sha256"], field=f"machine case {artifact_id}.rationale_sha256"
    )
    rationale_count = _safe_count(
        hunk["rationale_byte_count"], field=f"machine case {artifact_id}.rationale_byte_count"
    )
    if replacement_count == 0 and replacement_sha256 != EMPTY_SHA256:
        raise RevisionEvaluationError("zero-byte replacement must use the empty SHA-256 digest")
    if rationale_count == 0:
        raise RevisionEvaluationError("each proposed hunk must retain a non-empty rationale")
    runner_schema = _safe_id(
        hunk["runner_schema"], field=f"machine case {artifact_id}.runner_schema"
    )
    if runner_schema != LOCAL_DIFF_RUNNER_SCHEMA:
        raise RevisionEvaluationError("machine hunk runner schema is invalid")
    normalized: dict[str, object] = {
        "hunk_id": hunk_id,
        "source_start": start,
        "source_end": end,
        "replacement_sha256": replacement_sha256,
        "replacement_byte_count": replacement_count,
        "rationale_sha256": rationale_sha256,
        "rationale_byte_count": rationale_count,
        "displayed_diff_sha256": _safe_sha256(
            hunk["displayed_diff_sha256"],
            field=f"machine case {artifact_id}.displayed_diff_sha256",
        ),
        "runner_schema": runner_schema,
        "local_diff_verified": _safe_bool(
            hunk["local_diff_verified"],
            field=f"machine case {artifact_id}.local_diff_verified",
        ),
        "utf8_boundaries_verified": _safe_bool(
            hunk["utf8_boundaries_verified"],
            field=f"machine case {artifact_id}.utf8_boundaries_verified",
        ),
    }
    if normalized["displayed_diff_sha256"] != diff_receipt_digest(normalized):
        raise RevisionEvaluationError("machine hunk displayed diff digest is inconsistent")
    return normalized


def _validate_question_coverage_items(raw_coverage: object, *, field: str) -> list[dict[str, object]]:
    if not isinstance(raw_coverage, list):
        raise RevisionEvaluationError(f"{field}.question_coverage must be a list")
    normalized_coverage: list[dict[str, object]] = []
    seen_indexes: set[int] = set()
    for raw_item in raw_coverage:
        item = _mapping(raw_item, field=f"{field}.question_coverage.item")
        _exact_keys(
            item,
            frozenset({"question_index", "question_id", "status"}),
            field=f"{field}.question_coverage.item",
        )
        question_index = _safe_count(item["question_index"], field=f"{field}.question_index")
        if question_index in seen_indexes:
            raise RevisionEvaluationError(
                f"{field}.question_coverage has duplicate question indexes"
            )
        seen_indexes.add(question_index)
        question_id = _safe_id(item["question_id"], field=f"{field}.question_id")
        status = _mapping(item["status"], field=f"{field}.question_status")
        kind = status.get("kind")
        if kind == "represented":
            _exact_keys(
                status,
                frozenset({"kind", "change_ids"}),
                field=f"{field}.represented_status",
            )
            raw_change_ids = status["change_ids"]
            if not isinstance(raw_change_ids, list):
                raise RevisionEvaluationError(f"{field}.change_ids must be a list")
            change_ids: list[int] = []
            for raw_change_id in raw_change_ids:
                if (
                    not isinstance(raw_change_id, int)
                    or isinstance(raw_change_id, bool)
                    or raw_change_id < 0
                ):
                    raise RevisionEvaluationError(f"{field}.change_ids contains an invalid value")
                change_ids.append(raw_change_id)
            if change_ids != sorted(set(change_ids)):
                raise RevisionEvaluationError(
                    f"{field}.change_ids must be sorted and duplicate-free"
                )
            normalized_status: dict[str, object] = {"kind": kind, "change_ids": change_ids}
        elif kind == "intentionally_omitted":
            _exact_keys(
                status,
                frozenset({"kind", "reason_sha256", "reason_byte_count"}),
                field=f"{field}.omitted_status",
            )
            normalized_status = {
                "kind": kind,
                "reason_sha256": _safe_nonempty_sha256(
                    status["reason_sha256"], field=f"{field}.reason_sha256"
                ),
                "reason_byte_count": _safe_count(
                    status["reason_byte_count"], field=f"{field}.reason_byte_count"
                ),
            }
        elif kind == "not_addressed":
            _exact_keys(status, frozenset({"kind"}), field=f"{field}.not_addressed_status")
            normalized_status = {"kind": kind}
        else:
            raise RevisionEvaluationError(f"{field}.question status is invalid")
        normalized_coverage.append(
            {
                "question_index": question_index,
                "question_id": question_id,
                "status": normalized_status,
            }
        )
    return normalized_coverage


def _validate_approved_output(raw_approved: object, *, field: str) -> dict[str, object]:
    approved = _mapping(raw_approved, field=f"{field}.approved_output")
    _exact_keys(
        approved,
        frozenset(
            {
                "status",
                "decision_file_sha256",
                "decision_set_sha256",
                "proposal_sha256",
                "decision_count",
                "result_sha256",
                "result_byte_count",
            }
        ),
        field=f"{field}.approved_output",
    )
    status = approved["status"]
    if status == "not_composed":
        if any(
            approved[name] is not None
            for name in (
                "decision_file_sha256",
                "decision_set_sha256",
                "proposal_sha256",
                "result_sha256",
                "result_byte_count",
            )
        ):
            raise RevisionEvaluationError(
                f"{field}.not_composed output must not contain result facts"
            )
        if _safe_count(approved["decision_count"], field=f"{field}.decision_count") != 0:
            raise RevisionEvaluationError(f"{field}.not_composed decision count must be zero")
        return {
            "status": status,
            "decision_file_sha256": None,
            "decision_set_sha256": None,
            "proposal_sha256": None,
            "decision_count": 0,
            "result_sha256": None,
            "result_byte_count": None,
        }
    if status == "composed":
        return {
            "status": status,
            "decision_file_sha256": _safe_nonempty_sha256(
                approved["decision_file_sha256"], field=f"{field}.decision_file_sha256"
            ),
            "decision_set_sha256": _safe_nonempty_sha256(
                approved["decision_set_sha256"], field=f"{field}.decision_set_sha256"
            ),
            "proposal_sha256": _safe_nonempty_sha256(
                approved["proposal_sha256"], field=f"{field}.proposal_sha256"
            ),
            "decision_count": _safe_count(
                approved["decision_count"], field=f"{field}.decision_count"
            ),
            "result_sha256": _safe_nonempty_sha256(
                approved["result_sha256"], field=f"{field}.result_sha256"
            ),
            "result_byte_count": _safe_count(
                approved["result_byte_count"], field=f"{field}.result_byte_count"
            ),
        }
    raise RevisionEvaluationError(f"{field}.approved_output status is invalid")


def _validate_machine_extra_facts(value: Mapping[str, object], *, field: str) -> dict[str, object]:
    """Validate optional facts emitted by the production Rust evaluator."""
    extras: dict[str, object] = {}
    for name in (
        "review_context_sha256",
        "answers_sha256",
        "raw_revision_response_sha256",
        "proposal_sha256",
        "artifact_lens_sha256",
        "displayed_diff_sha256",
    ):
        if name in value:
            extras[name] = _safe_nonempty_sha256(value[name], field=f"{field}.{name}")
    for name in ("source_revision", "source_generation"):
        if name in value:
            extras[name] = _safe_count(value[name], field=f"{field}.{name}")
    if "question_coverage" in value:
        extras["question_coverage"] = _validate_question_coverage_items(
            value["question_coverage"], field=field
        )
    if "approved_output" in value:
        extras["approved_output"] = _validate_approved_output(
            value["approved_output"], field=field
        )
    return extras


def _validate_machine_cases(
    value: object,
    verification: evaluation.ManifestVerification,
    registry: EligibilityRegistry | None,
) -> dict[str, _MachineCase]:
    expected_ids = _expected_artifact_ids(verification)
    cases = _case_mapping(value, field="machine cases", expected_ids=expected_ids)
    registry_by_id = {} if registry is None else registry.by_artifact()
    artifact_by_id = {artifact.artifact_id: artifact for artifact in verification.artifacts}
    result: dict[str, _MachineCase] = {}
    for artifact_id in expected_ids:
        case = cases[artifact_id]
        _reject_forbidden_content(case, field=f"machine case {artifact_id}")
        _reject_machine_ui_claims(case, field=f"machine case {artifact_id}")
        case_keys = set(case)
        if not _MACHINE_CASE_KEYS.issubset(case_keys) or case_keys - (
            _MACHINE_CASE_KEYS | _MACHINE_EXTRA_KEYS
        ):
            raise RevisionEvaluationError(f"machine case {artifact_id} has an invalid schema")
        if case["artifact_id"] != artifact_id:
            raise RevisionEvaluationError("machine case artifact_id does not match its map key")
        artifact = artifact_by_id[artifact_id]
        corpus_sha = _safe_sha256(
            case["corpus_artifact_sha256"],
            field=f"machine case {artifact_id}.corpus_artifact_sha256",
        )
        corpus_count = _safe_count(
            case["corpus_artifact_byte_count"],
            field=f"machine case {artifact_id}.corpus_artifact_byte_count",
        )
        if corpus_sha != artifact.sha256 or corpus_count != artifact.byte_count:
            raise RevisionEvaluationError(
                "machine corpus artifact identity does not match the fresh manifest"
            )
        request_sha = _safe_sha256(
            case["request_artifact_sha256"],
            field=f"machine case {artifact_id}.request_artifact_sha256",
        )
        request_count = _safe_count(
            case["request_artifact_byte_count"],
            field=f"machine case {artifact_id}.request_artifact_byte_count",
        )
        if request_sha != artifact.sha256 or request_count != artifact.byte_count:
            raise RevisionEvaluationError(
                "machine request artifact identity does not match the fresh manifest"
            )
        corpus_lens = case["corpus_artifact_lens"]
        if not isinstance(corpus_lens, str) or corpus_lens != artifact.lens:
            raise RevisionEvaluationError(
                "machine corpus artifact lens does not match the fresh manifest"
            )
        review_scope_sha = _safe_sha256(
            case["review_scope_sha256"],
            field=f"machine case {artifact_id}.review_scope_sha256",
        )
        review_scope_count = _safe_count(
            case["review_scope_byte_count"],
            field=f"machine case {artifact_id}.review_scope_byte_count",
        )
        editable_sha = _safe_sha256(
            case["editable_source_sha256"],
            field=f"machine case {artifact_id}.editable_source_sha256",
        )
        editable_count = _safe_count(
            case["editable_source_byte_count"],
            field=f"machine case {artifact_id}.editable_source_byte_count",
        )
        source_binding_sha = _safe_sha256(
            case["source_binding_sha256"],
            field=f"machine case {artifact_id}.source_binding_sha256",
        )
        if len(artifact.files) == 1:
            sole_file = artifact.files[0]
            if editable_sha != sole_file.sha256 or editable_count != sole_file.byte_count:
                raise RevisionEvaluationError(
                    "machine editable source does not match the fresh single-file corpus artifact"
                )
        elif corpus_lens == "Agent Skill":
            skill_path = f"{artifact.path}/SKILL.md"
            skill_file = next((item for item in artifact.files if item.path == skill_path), None)
            if (
                skill_file is None
                or editable_sha != skill_file.sha256
                or editable_count != skill_file.byte_count
            ):
                raise RevisionEvaluationError(
                    "machine editable source does not match the fresh Agent Skill entrypoint"
                )
        raw_changes = case["changes"]
        if not isinstance(raw_changes, list):
            raise RevisionEvaluationError(f"machine case {artifact_id}.changes must be a list")
        if len(raw_changes) > MAX_REVISION_CHANGES:
            raise RevisionEvaluationError("machine revision contains too many ChangeId groups")
        changes: list[Mapping[str, object]] = []
        change_ids: set[str] = set()
        all_hunk_ids: set[str] = set()
        all_ranges: list[tuple[int, int]] = []
        for raw_change in raw_changes:
            change = _mapping(raw_change, field=f"machine case {artifact_id}.change")
            if set(change) != _MACHINE_CHANGE_KEYS:
                raise RevisionEvaluationError(
                    f"machine case {artifact_id}.change has an invalid schema"
                )
            change_id = _safe_id(
                change["change_id"], field=f"machine case {artifact_id}.change_id"
            )
            if change_id in change_ids:
                raise RevisionEvaluationError("machine ChangeId values must be unique")
            change_ids.add(change_id)
            intent_ids = _safe_id_list(
                change["intent_change_ids"],
                field=f"machine case {artifact_id}.intent_change_ids",
            )
            raw_hunks = change["hunks"]
            if not isinstance(raw_hunks, list):
                raise RevisionEvaluationError("machine ChangeId hunks must be a list")
            if not raw_hunks:
                raise RevisionEvaluationError(
                    "machine ChangeId groups must contain at least one hunk"
                )
            hunks: list[dict[str, object]] = []
            hunk_ids: set[str] = set()
            for raw_hunk in raw_hunks:
                hunk = _validate_machine_hunk(
                    raw_hunk,
                    artifact_id=artifact_id,
                    editable_source_byte_count=editable_count,
                )
                hunk_id = str(hunk["hunk_id"])
                if hunk_id in hunk_ids or hunk_id in all_hunk_ids:
                    raise RevisionEvaluationError("machine hunk identifiers must be unique")
                hunk_ids.add(hunk_id)
                all_hunk_ids.add(hunk_id)
                hunks.append(hunk)
                all_ranges.append((int(hunk["source_start"]), int(hunk["source_end"])))  # type: ignore[arg-type]
            changes.append(
                {
                    "change_id": change_id,
                    "intent_change_ids": list(intent_ids),
                    "hunks": hunks,
                }
            )
        if len(all_ranges) > MAX_REVISION_HUNKS:
            raise RevisionEvaluationError("machine revision contains too many hunks")
        if [str(change["change_id"]) for change in changes] != sorted(
            change_ids, key=_natural_id_key
        ):
            raise RevisionEvaluationError(
                "machine ChangeId groups must be sorted and duplicate-free"
            )
        previous: tuple[int, int] | None = None
        for start, end in sorted(all_ranges):
            if previous is not None and (start <= previous[0] or start < previous[1]):
                raise RevisionEvaluationError("machine hunk source ranges overlap")
            previous = (start, end)
        answered = _safe_id_list(
            case["answered_material_question_ids"],
            field=f"machine case {artifact_id}.answered_material_question_ids",
        )
        represented = _safe_id_list(
            case["represented_question_ids"],
            field=f"machine case {artifact_id}.represented_question_ids",
        )
        omitted = _safe_id_list(
            case["intentionally_omitted_question_ids"],
            field=f"machine case {artifact_id}.intentionally_omitted_question_ids",
        )
        if (
            set(represented) & set(omitted)
            or not set(represented).issubset(set(answered))
            or not set(answered).issubset(set(represented) | set(omitted))
        ):
            raise RevisionEvaluationError("machine question coverage is incomplete or overlapping")
        if registry is not None and not set(answered).issubset(
            set(registry_by_id[artifact_id].material_question_ids)
        ):
            raise RevisionEvaluationError(
                "machine answered questions are not fixed by the eligibility registry"
            )
        reject_all = _validate_reject_all(
            case["reject_all"], field=f"machine case {artifact_id}.reject_all"
        )
        if (
            reject_all["source_sha256"] != editable_sha
            or reject_all["source_byte_count"] != editable_count
        ):
            raise RevisionEvaluationError("machine reject-all source does not match editable source")
        extra_facts = _validate_machine_extra_facts(case, field=f"machine case {artifact_id}")
        if registry is not None:
            expected_intents = set(registry_by_id[artifact_id].intent_violating_change_ids)
            actual_intents = {
                str(intent_id)
                for change in changes
                for intent_id in change["intent_change_ids"]  # type: ignore[index]
            }
            if actual_intents != expected_intents:
                raise RevisionEvaluationError(
                    "machine intent_change_ids must exactly match the eligibility registry union"
                )
        approved = extra_facts.get("approved_output")
        if isinstance(approved, Mapping) and approved.get("status") == "composed":
            if approved.get("proposal_sha256") != extra_facts.get("proposal_sha256"):
                raise RevisionEvaluationError(
                    "machine approved output is bound to a different proposal"
                )
            if approved.get("decision_count") != len(changes):
                raise RevisionEvaluationError("machine approved output does not cover every ChangeId")
        coverage = extra_facts.get("question_coverage")
        if not isinstance(coverage, list):
            raise RevisionEvaluationError(
                f"machine case {artifact_id} must include question_coverage"
            )
        coverage_ids: set[str] = set()
        coverage_indexes: set[int] = set()
        known_change_indexes = set(range(len(changes)))
        for item in coverage:
            item_map = _mapping(item, field=f"machine case {artifact_id}.question_coverage.item")
            question_index = _safe_count(
                item_map["question_index"], field=f"machine case {artifact_id}.question_index"
            )
            question_id = _safe_id(
                item_map["question_id"], field=f"machine case {artifact_id}.question_id"
            )
            if question_index in coverage_indexes or question_id in coverage_ids:
                raise RevisionEvaluationError(
                    "machine question coverage identifiers must be unique"
                )
            coverage_indexes.add(question_index)
            coverage_ids.add(question_id)
            status = _mapping(
                item_map["status"], field=f"machine case {artifact_id}.question_status"
            )
            kind = status["kind"]
            if kind == "represented":
                if question_id not in set(represented):
                    raise RevisionEvaluationError(
                        "machine represented coverage is not in represented_question_ids"
                    )
                raw_change_ids = status["change_ids"]
                if not raw_change_ids or not set(raw_change_ids).issubset(known_change_indexes):  # type: ignore[arg-type]
                    raise RevisionEvaluationError(
                        "machine question coverage references an unknown ChangeId"
                    )
            elif kind == "intentionally_omitted":
                if question_id not in set(omitted):
                    raise RevisionEvaluationError(
                        "machine omitted coverage is not in intentionally_omitted_question_ids"
                    )
            elif kind == "not_addressed":
                if question_id in set(answered) | set(represented) | set(omitted):
                    raise RevisionEvaluationError(
                        "machine not-addressed coverage contradicts question lists"
                    )
            else:
                raise RevisionEvaluationError("machine question coverage status is invalid")
        if not (set(answered) | set(represented) | set(omitted)) <= coverage_ids:
            raise RevisionEvaluationError("machine question coverage omits a listed question")
        total_replacement = sum(
            int(hunk["replacement_byte_count"])
            for change in changes
            for hunk in change["hunks"]  # type: ignore[index]
        )
        total_deleted = sum(end - start for start, end in all_ranges)
        if total_replacement > MAX_REVISION_REPLACEMENT_BYTES:
            raise RevisionEvaluationError("machine replacement output exceeds the production bound")
        if total_replacement + editable_count - total_deleted > MAX_REVISION_OUTPUT_BYTES:
            raise RevisionEvaluationError("machine composed output exceeds the production bound")
        if any(
            int(hunk["rationale_byte_count"]) > MAX_REVISION_RATIONALE_BYTES
            or int(hunk["replacement_byte_count"]) > MAX_REVISION_REPLACEMENT_BYTES
            for change in changes
            for hunk in change["hunks"]  # type: ignore[index]
        ):
            raise RevisionEvaluationError(
                "machine rationale or replacement exceeds the production bound"
            )
        result[artifact_id] = _MachineCase(
            artifact_id=artifact_id,
            corpus_artifact_sha256=corpus_sha,
            corpus_artifact_byte_count=corpus_count,
            request_artifact_sha256=request_sha,
            request_artifact_byte_count=request_count,
            corpus_artifact_lens=corpus_lens,
            review_scope_sha256=review_scope_sha,
            review_scope_byte_count=review_scope_count,
            editable_source_sha256=editable_sha,
            editable_source_byte_count=editable_count,
            source_binding_sha256=source_binding_sha,
            changes=tuple(_freeze(change) for change in changes),  # type: ignore[arg-type]
            answered_material_question_ids=answered,
            represented_question_ids=represented,
            intentionally_omitted_question_ids=omitted,
            reject_all=MappingProxyType(dict(reject_all)),
            extra_facts=MappingProxyType(dict(_freeze(extra_facts))),  # type: ignore[arg-type]
        )
    return result


def _machine_case_payload(case: _MachineCase) -> dict[str, object]:
    payload: dict[str, object] = {
        "artifact_id": case.artifact_id,
        "corpus_artifact_sha256": case.corpus_artifact_sha256,
        "corpus_artifact_byte_count": case.corpus_artifact_byte_count,
        "request_artifact_sha256": case.request_artifact_sha256,
        "request_artifact_byte_count": case.request_artifact_byte_count,
        "corpus_artifact_lens": case.corpus_artifact_lens,
        "review_scope_sha256": case.review_scope_sha256,
        "review_scope_byte_count": case.review_scope_byte_count,
        "editable_source_sha256": case.editable_source_sha256,
        "editable_source_byte_count": case.editable_source_byte_count,
        "source_binding_sha256": case.source_binding_sha256,
        "changes": [_copy(change) for change in case.changes],
        "answered_material_question_ids": list(case.answered_material_question_ids),
        "represented_question_ids": list(case.represented_question_ids),
        "intentionally_omitted_question_ids": list(case.intentionally_omitted_question_ids),
        "reject_all": _copy(case.reject_all),
    }
    payload.update(_copy(case.extra_facts))  # type: ignore[arg-type]
    return payload


def _machine_receipt_normalized_digest(
    *,
    schema: str,
    corpus_version: str,
    manifest_sha256: str,
    runner_schema: str,
    runner_executable_sha256: str,
    cases: Mapping[str, dict[str, object]],
) -> str:
    return canonical_registry_digest(
        {
            "schema": schema,
            "corpus_version": corpus_version,
            "manifest_sha256": manifest_sha256,
            "runner_schema": runner_schema,
            "runner_executable_sha256": runner_executable_sha256,
            "cases": {artifact_id: cases[artifact_id] for artifact_id in sorted(cases)},
        }
    )


def load_machine_receipt(
    path: Path,
    verification: evaluation.ManifestVerification,
    *,
    approved_machine_receipt_sha256: str,
    approved_runner_executable_sha256: str,
) -> MachineReceipt:
    """Load a v2 machine receipt and bind both external hashes."""
    fresh = _fresh_verification(verification)
    corpus_root = (fresh.root / CORPUS_RELATIVE).resolve()
    path = _external_path(path, corpus_root, field="machine receipt")
    if not path.is_file():
        raise RevisionEvaluationError("machine receipt must be an external regular file")
    approved_machine_receipt_sha256 = _safe_nonempty_sha256(
        approved_machine_receipt_sha256, field="approved_machine_receipt_sha256"
    )
    approved_runner_executable_sha256 = _safe_nonempty_sha256(
        approved_runner_executable_sha256, field="approved_runner_executable_sha256"
    )
    value, raw_sha256 = _json_load(path)
    if raw_sha256 != approved_machine_receipt_sha256:
        raise RevisionEvaluationError("machine receipt raw digest does not match its external anchor")
    _reject_forbidden_content(value, field="machine receipt")
    _reject_machine_ui_claims(value, field="machine receipt")
    payload = _mapping(value, field="machine receipt")
    _exact_keys(payload, _MACHINE_RECEIPT_KEYS, field="machine receipt")
    if payload["schema"] != MACHINE_RECEIPT_SCHEMA:
        raise RevisionEvaluationError("machine receipt schema is invalid")
    if (
        payload["corpus_version"] != fresh.corpus_version
        or payload["manifest_sha256"] != fresh.manifest_sha256
    ):
        raise RevisionEvaluationError(
            "machine receipt corpus identity does not match the fresh manifest"
        )
    runner_schema = _safe_id(payload["runner_schema"], field="machine receipt.runner_schema")
    if runner_schema != LOCAL_DIFF_RUNNER_SCHEMA:
        raise RevisionEvaluationError("machine receipt runner schema is invalid")
    runner_executable_sha256 = _safe_sha256(
        payload["runner_executable_sha256"],
        field="machine receipt.runner_executable_sha256",
    )
    if runner_executable_sha256 != approved_runner_executable_sha256:
        raise RevisionEvaluationError(
            "machine receipt executable digest does not match its external anchor"
        )
    normalized_cases = _validate_machine_cases(payload["cases"], fresh, None)
    case_payloads = {
        artifact_id: _machine_case_payload(normalized_cases[artifact_id])
        for artifact_id in _expected_artifact_ids(fresh)
    }
    normalized_sha256 = _machine_receipt_normalized_digest(
        schema=MACHINE_RECEIPT_SCHEMA,
        corpus_version=fresh.corpus_version,
        manifest_sha256=fresh.manifest_sha256,
        runner_schema=runner_schema,
        runner_executable_sha256=runner_executable_sha256,
        cases=case_payloads,
    )
    receipt = MachineReceipt(
        schema=MACHINE_RECEIPT_SCHEMA,
        corpus_version=fresh.corpus_version,
        manifest_sha256=fresh.manifest_sha256,
        runner_schema=runner_schema,
        runner_executable_sha256=runner_executable_sha256,
        receipt_sha256=raw_sha256,
        normalized_sha256=normalized_sha256,
        cases=tuple(
            (artifact_id, case_payloads[artifact_id])
            for artifact_id in _expected_artifact_ids(fresh)
        ),
    )
    object.__setattr__(
        receipt,
        "trust_token",
        _MachineReceiptTrust(receipt, token=_MACHINE_RECEIPT_TRUST_TOKEN),
    )
    return receipt


def _ensure_machine_receipt(
    receipt: MachineReceipt,
    verification: evaluation.ManifestVerification,
    registry: EligibilityRegistry,
    *,
    approved_machine_receipt_sha256: str,
    approved_runner_executable_sha256: str,
) -> tuple[MachineReceipt, dict[str, _MachineCase]]:
    if not isinstance(receipt, MachineReceipt):
        raise RevisionEvaluationError("machine facts must come from load_machine_receipt")
    if not isinstance(receipt.trust_token, _MachineReceiptTrust) or not receipt.trust_token.belongs_to(
        receipt
    ):
        raise RevisionEvaluationError("machine facts must come from load_machine_receipt")
    if receipt.receipt_sha256 != _safe_nonempty_sha256(
        approved_machine_receipt_sha256, field="approved_machine_receipt_sha256"
    ):
        raise RevisionEvaluationError("machine receipt trust anchor does not match")
    if receipt.runner_executable_sha256 != _safe_nonempty_sha256(
        approved_runner_executable_sha256, field="approved_runner_executable_sha256"
    ):
        raise RevisionEvaluationError("machine receipt executable anchor does not match")
    fresh = _fresh_verification(verification)
    if receipt.schema != MACHINE_RECEIPT_SCHEMA:
        raise RevisionEvaluationError("machine receipt schema is invalid")
    if receipt.corpus_version != fresh.corpus_version or receipt.manifest_sha256 != fresh.manifest_sha256:
        raise RevisionEvaluationError("machine receipt corpus identity is stale")
    machine = _validate_machine_cases(receipt.by_artifact(), fresh, registry)
    case_payloads = {
        artifact_id: _machine_case_payload(machine[artifact_id]) for artifact_id in machine
    }
    normalized = _machine_receipt_normalized_digest(
        schema=receipt.schema,
        corpus_version=receipt.corpus_version,
        manifest_sha256=receipt.manifest_sha256,
        runner_schema=receipt.runner_schema,
        runner_executable_sha256=receipt.runner_executable_sha256,
        cases=case_payloads,
    )
    if normalized != receipt.normalized_sha256:
        raise RevisionEvaluationError("machine receipt facts were altered after loading")
    return receipt, machine
