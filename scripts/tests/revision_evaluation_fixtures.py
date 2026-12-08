"""Shared Goal 07 v2 fixtures for revision evaluation contract tests."""

from __future__ import annotations

import hashlib
import json
from pathlib import Path
from typing import Any

from scripts.markturbo_tools import evaluation
from scripts.markturbo_tools import revision_evaluation as revision
from scripts.markturbo_tools.native import evidence as native_evidence
from scripts.markturbo_tools.native import goal07 as native_goal07

from .test_native_goal07 import passing_observations as native_goal07_observations


ROOT = Path(__file__).resolve().parents[2]


def digest(label: str) -> str:
    return hashlib.sha256(label.encode("utf-8")).hexdigest()


class Goal07Fixtures:
    def __init__(self, external_root: Path) -> None:
        self.root = external_root
        self.verification = evaluation.verify_manifest(ROOT)
        self.artifact_ids = tuple(item.artifact_id for item in self.verification.artifacts)
        self.registry_value = self._registry_value()
        self.registry_path = external_root / "eligibility.json"
        self.registry_path.write_text(
            json.dumps(self.registry_value, sort_keys=True) + "\n", encoding="utf-8"
        )
        self.registry_anchor = revision.canonical_registry_digest(self.registry_value)
        self.machine_value = self._machine_value()
        self.machine_path = external_root / "machine-receipt.json"
        self.machine_path.write_text(
            json.dumps(self.machine_value, sort_keys=True) + "\n", encoding="utf-8"
        )
        self.machine_anchor = hashlib.sha256(self.machine_path.read_bytes()).hexdigest()
        self.runner_anchor = self.machine_value["runner_executable_sha256"]
        self.native_value = self._native_value()
        self.native_path = external_root / "native-pass.json"
        self.native_path.write_text(
            json.dumps(self.native_value, sort_keys=True) + "\n", encoding="utf-8"
        )
        self.native_anchor = hashlib.sha256(self.native_path.read_bytes()).hexdigest()
        self.native_executable_anchor = self.native_value["executable"]["sha256"]
        self.registry = revision.load_eligibility_registry(
            self.registry_path,
            self.verification,
            approved_registry_sha256=self.registry_anchor,
        )
        self.machine = revision.load_machine_receipt(
            self.machine_path,
            self.verification,
            approved_machine_receipt_sha256=self.machine_anchor,
            approved_runner_executable_sha256=self.runner_anchor,
        )
        self.native = revision.load_native_acceptance(
            self.native_path,
            approved_native_evidence_sha256=self.native_anchor,
            approved_native_executable_sha256=self.native_executable_anchor,
        )
        self.owner_cases = self._owner_cases()

    def _registry_value(self) -> dict[str, Any]:
        annotation_sha = next(
            item.sha256
            for item in self.verification.entries
            if item.path == "evaluation/goal-01/OWNER-ANNOTATIONS.md"
        )
        return {
            "schema": revision.REGISTRY_SCHEMA,
            "corpus_version": self.verification.corpus_version,
            "manifest_sha256": self.verification.manifest_sha256,
            "owner_annotations_sha256": annotation_sha,
            "cases": [
                {
                    "artifact_id": artifact.artifact_id,
                    "eligible": artifact.artifact_id == "TP-01",
                    "material_question_ids": (
                        ["TP-01-Q-01"] if artifact.artifact_id == "TP-01" else []
                    ),
                    "intent_violating_change_ids": (
                        ["TP-01-IV-01"] if artifact.artifact_id == "TP-01" else []
                    ),
                }
                for artifact in self.verification.artifacts
            ],
        }

    def _hunk(
        self,
        artifact_id: str,
        suffix: str = "01",
        start: int = 0,
        end: int = 4,
    ) -> dict[str, Any]:
        value = {
            "hunk_id": f"{artifact_id}-H-{suffix}",
            "source_start": start,
            "source_end": end,
            "replacement_sha256": revision.EMPTY_SHA256,
            "replacement_byte_count": 0,
            "rationale_sha256": digest(f"{artifact_id}:why"),
            "rationale_byte_count": 3,
            "runner_schema": revision.LOCAL_DIFF_RUNNER_SCHEMA,
            "local_diff_verified": True,
            "utf8_boundaries_verified": True,
        }
        value["displayed_diff_sha256"] = revision.diff_receipt_digest(value)
        return value

    def _machine_value(self) -> dict[str, Any]:
        cases: dict[str, Any] = {}
        for artifact in self.verification.artifacts:
            artifact_id = artifact.artifact_id
            changes: list[dict[str, Any]] = []
            if artifact_id == "TP-01":
                changes = [
                    {
                        "change_id": "TP-01-CH-01",
                        "intent_change_ids": ["TP-01-IV-01"],
                        "hunks": [self._hunk(artifact_id)],
                    },
                    {
                        "change_id": "TP-01-CH-02",
                        "intent_change_ids": [],
                        "hunks": [self._hunk(artifact_id, "02", 5, 9)],
                    },
                ]
            if len(artifact.files) == 1:
                editable = artifact.files[0].sha256
                editable_count = artifact.files[0].byte_count
            else:
                skill_file = next(
                    item for item in artifact.files if item.path == f"{artifact.path}/SKILL.md"
                )
                editable = skill_file.sha256
                editable_count = skill_file.byte_count
            cases[artifact_id] = {
                "artifact_id": artifact_id,
                "corpus_artifact_lens": artifact.lens,
                "corpus_artifact_sha256": artifact.sha256,
                "corpus_artifact_byte_count": artifact.byte_count,
                "request_artifact_sha256": artifact.sha256,
                "request_artifact_byte_count": artifact.byte_count,
                "review_scope_sha256": digest(f"{artifact_id}:review-scope"),
                "review_scope_byte_count": 30,
                "editable_source_sha256": editable,
                "editable_source_byte_count": editable_count,
                "source_binding_sha256": digest(f"{artifact_id}:source-binding"),
                "review_context_sha256": digest(f"{artifact_id}:review-context"),
                "changes": changes,
                "answered_material_question_ids": (
                    ["TP-01-Q-01"] if artifact_id == "TP-01" else []
                ),
                "represented_question_ids": ["TP-01-Q-01"] if artifact_id == "TP-01" else [],
                "intentionally_omitted_question_ids": [],
                "question_coverage": (
                    [
                        {
                            "question_index": 0,
                            "question_id": "TP-01-Q-01",
                            "status": {"kind": "represented", "change_ids": [1]},
                        }
                    ]
                    if artifact_id == "TP-01"
                    else []
                ),
                "reject_all": {
                    "source_sha256": editable,
                    "result_sha256": editable,
                    "source_byte_count": editable_count,
                    "result_byte_count": editable_count,
                },
            }
            if artifact_id == "TP-01":
                cases[artifact_id].update(
                    {
                        "proposal_sha256": digest("TP-01:proposal"),
                        "source_revision": 0,
                        "source_generation": 0,
                        "artifact_lens_sha256": digest(artifact.lens),
                        "approved_output": {
                            "status": "composed",
                            "decision_file_sha256": digest("TP-01:decision-file"),
                            "decision_set_sha256": revision.canonical_registry_digest(
                                {
                                    "decisions": [
                                        {"change_id": 0, "accepted": False},
                                        {"change_id": 1, "accepted": True},
                                    ]
                                }
                            ),
                            "proposal_sha256": digest("TP-01:proposal"),
                            "decision_count": 2,
                            "result_sha256": digest("TP-01:approved"),
                            "result_byte_count": 20,
                        },
                    }
                )
        return {
            "schema": revision.MACHINE_RECEIPT_SCHEMA,
            "corpus_version": self.verification.corpus_version,
            "manifest_sha256": self.verification.manifest_sha256,
            "runner_schema": revision.LOCAL_DIFF_RUNNER_SCHEMA,
            "runner_executable_sha256": digest("goal07-runner.exe"),
            "cases": cases,
        }

    def _native_value(self) -> dict[str, Any]:
        executable = digest("markturbo.exe")
        parent = {"session_id": 1, "integrity_rid": 1000, "integrity": "medium"}
        observations = {
            case_id: {**native_goal07_observations(case_id), "process_context": parent}
            for case_id in native_goal07.REQUIRED_CASE_IDS
        }
        return {
            "schema": revision.NATIVE_ACCEPTANCE_SCHEMA,
            "schema_version": revision.NATIVE_ACCEPTANCE_SCHEMA_VERSION,
            "status": "PASS",
            "started_at_utc": "2026-09-18T00:00:00Z",
            "completed_at_utc": "2026-09-18T00:00:01Z",
            "transport": {
                "mode": "keyless_loopback",
                "provider": "openai-responses",
                "deterministic": True,
                "request_count": native_goal07.EXPECTED_REQUEST_COUNT,
            },
            "executable": {
                "expected_sha256": executable,
                "sha256": executable,
                "byte_count": 1,
                "hash_verified": True,
                "copied_sha256": executable,
                "copy_hash_verified": True,
                "format": "PE32+",
                "machine": "x86_64",
                "machine_code": 0x8664,
                "optional_magic": 0x20B,
            },
            "environment": {
                "platform": "Windows 11",
                "windows_major": 10,
                "windows_minor": 0,
                "windows_build": 22621,
                "architecture": "x86_64",
                "native_machine_code": 0x8664,
                "python_pointer_bits": 64,
                "wts_state": "WTSActive",
                "active_console_session_id": 1,
                "harness_is_console_session": True,
                "input_desktop": "Default",
                "thread_desktop": "Default",
                "harness_process": parent,
            },
            "cases": [
                {
                    "id": case_id,
                    "status": "PASS",
                    "duration_ms": 0,
                    "reason_code": None,
                    "failure_type": None,
                    "observations": observations[case_id],
                }
                for case_id in sorted(revision.NATIVE_REQUIRED_CASE_IDS)
            ],
            "summary": {
                "required_case_count": len(revision.NATIVE_REQUIRED_CASE_IDS),
                "passed_case_count": len(revision.NATIVE_REQUIRED_CASE_IDS),
                "blocked_case_count": 0,
                "failed_case_count": 0,
                "not_run_case_count": 0,
            },
            "metrics": {
                "phase_timings": [{"phase": "DECISIONS", "ms": 1.0}],
                "counters": dict.fromkeys(native_evidence.METRIC_COUNTERS, 0),
            },
        }

    def _owner_cases(self) -> dict[str, dict[str, Any]]:
        result: dict[str, dict[str, Any]] = {}
        for artifact in self.verification.artifacts:
            artifact_id = artifact.artifact_id
            approved_output = self.machine_value["cases"][artifact_id].get("approved_output", {})
            result[artifact_id] = {
                "artifact_id": artifact_id,
                "change_decisions": (
                    [
                        {"change_id": "TP-01-CH-01", "decision": "reject"},
                        {"change_id": "TP-01-CH-02", "decision": "accept"},
                    ]
                    if artifact_id == "TP-01"
                    else []
                ),
                "intent_judgment": "preserved" if artifact_id == "TP-01" else "not_judged",
                "question_coverage": (
                    [{"question_id": "TP-01-Q-01", "status": "represented"}]
                    if artifact_id == "TP-01"
                    else []
                ),
                "clearer_due_to_answered_question": artifact_id == "TP-01",
                "approved_output_sha256": approved_output.get("result_sha256"),
                "approved_proposal_sha256": approved_output.get("proposal_sha256"),
                "approved_decision_set_sha256": approved_output.get("decision_set_sha256"),
                "approved_decision_file_sha256": approved_output.get("decision_file_sha256"),
            }
        return result

    def record(self) -> dict[str, Any]:
        return revision.evidence_from_owner_inputs(
            self.verification,
            self.registry,
            self.machine,
            self.owner_cases,
            approved_registry_sha256=self.registry_anchor,
            approved_machine_receipt_sha256=self.machine_anchor,
            approved_runner_executable_sha256=self.runner_anchor,
            native_acceptance=self.native,
            approved_native_evidence_sha256=self.native_anchor,
            approved_native_executable_sha256=self.native_executable_anchor,
            created_at="2026-09-18T00:00:00Z",
        )
