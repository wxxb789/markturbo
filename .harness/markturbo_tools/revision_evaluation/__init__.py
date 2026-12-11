"""Content-free Goal 07 revision evaluation tooling and CLI."""

from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path

from .. import evaluation
from .evidence import (
    evidence_from_owner_inputs,
    scaffold_evidence,
    validate_evidence,
    write_evidence,
)
from .inputs import (
    load_eligibility_registry,
    load_native_acceptance,
    load_owner_inputs,
)
from .machine import load_machine_receipt
from .schema import (
    CORPUS_RELATIVE,
    EMPTY_SHA256,
    EVIDENCE_SCHEMA,
    EXPECTED_ARTIFACT_COUNT,
    LOCAL_DIFF_RUNNER_SCHEMA,
    MACHINE_RECEIPT_SCHEMA,
    MAX_EXTERNAL_JSON_BYTES,
    MAX_JSON_INTEGER_DIGITS,
    MAX_METADATA_NESTING_DEPTH,
    MAX_REVISION_CHANGES,
    MAX_REVISION_HUNKS,
    MAX_REVISION_OUTPUT_BYTES,
    MAX_REVISION_RATIONALE_BYTES,
    MAX_REVISION_REPLACEMENT_BYTES,
    NATIVE_ACCEPTANCE_SCHEMA,
    NATIVE_ACCEPTANCE_SCHEMA_VERSION,
    NATIVE_REQUIRED_CASE_IDS,
    REASON_PATTERN,
    REGISTRY_SCHEMA,
    REPO,
    REVISION_CONTRACT,
    SHA256_PATTERN,
    STABLE_ID_PATTERN,
    TIMESTAMP_PATTERN,
    EligibilityCase,
    EligibilityRegistry,
    MachineReceipt,
    NativeAcceptance,
    NativeAcceptanceEvidence,
    NativePassEvidence,
    OwnerInputRequired,
    RevisionEvaluationError,
    canonical_registry_digest,
    diff_receipt_digest,
)


def _print_json(value: Mapping[str, object]) -> None:
    print(json.dumps(value, indent=2, sort_keys=True, ensure_ascii=True))


def _add_external_args(subparser: argparse.ArgumentParser) -> None:
    subparser.add_argument("--eligibility-registry", dest="eligibility_registry", type=Path)
    subparser.add_argument("--approved-registry-sha256")
    subparser.add_argument("--machine-receipt", dest="machine_receipt", type=Path)
    subparser.add_argument("--approved-machine-receipt-sha256")
    subparser.add_argument(
        "--approved-runner-executable-sha256",
        dest="approved_runner_executable_sha256",
    )
    subparser.add_argument("--native-evidence", dest="native_evidence", type=Path)
    subparser.add_argument(
        "--approved-native-evidence-sha256",
        dest="approved_native_evidence_sha256",
    )
    subparser.add_argument(
        "--approved-native-executable-sha256",
        dest="approved_native_executable_sha256",
    )


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(
        prog="revision-evaluation",
        description="Verify Goal 07 revision evaluation facts and owner evidence.",
    )
    subcommands = result.add_subparsers(dest="command", required=True)
    scaffold = subcommands.add_parser(
        "scaffold",
        allow_abbrev=False,
        help="Write a fail-closed owner-input scaffold.",
    )
    scaffold.add_argument("--root", type=Path, default=REPO, help=argparse.SUPPRESS)
    scaffold.add_argument("--evidence", type=Path)
    scaffold.add_argument("--created-at", help=argparse.SUPPRESS)
    _add_external_args(scaffold)
    record = subcommands.add_parser(
        "record",
        allow_abbrev=False,
        help="Record owner-local revision judgments.",
    )
    record.add_argument("--root", type=Path, default=REPO, help=argparse.SUPPRESS)
    record.add_argument("--owner-input-dir", type=Path)
    record.add_argument("--evidence", type=Path)
    record.add_argument("--created-at", help=argparse.SUPPRESS)
    _add_external_args(record)
    return result


def _load_external_inputs(
    namespace: argparse.Namespace, verification: evaluation.ManifestVerification
) -> tuple[EligibilityRegistry, MachineReceipt, NativeAcceptance]:
    required = (
        namespace.eligibility_registry,
        namespace.approved_registry_sha256,
        namespace.machine_receipt,
        namespace.approved_machine_receipt_sha256,
        namespace.approved_runner_executable_sha256,
        namespace.native_evidence,
        namespace.approved_native_evidence_sha256,
        namespace.approved_native_executable_sha256,
    )
    if any(item is None for item in required):
        raise OwnerInputRequired(
            "registry, machine receipt, native PASS evidence, and all external anchors are required"
        )
    registry = load_eligibility_registry(
        namespace.eligibility_registry,
        verification,
        approved_registry_sha256=namespace.approved_registry_sha256,
    )
    machine = load_machine_receipt(
        namespace.machine_receipt,
        verification,
        approved_machine_receipt_sha256=namespace.approved_machine_receipt_sha256,
        approved_runner_executable_sha256=namespace.approved_runner_executable_sha256,
    )
    native = load_native_acceptance(
        namespace.native_evidence,
        approved_native_evidence_sha256=namespace.approved_native_evidence_sha256,
        approved_native_executable_sha256=namespace.approved_native_executable_sha256,
        root=namespace.root,
    )
    return registry, machine, native


def _write_or_print(
    evidence: Mapping[str, object],
    *,
    output: Path | None,
    root: Path,
    validation_kwargs: Mapping[str, object] | None = None,
) -> None:
    if output is None:
        _print_json(evidence)
    else:
        write_evidence(output, evidence, root=root, **dict(validation_kwargs or {}))


def main(argv: Sequence[str] | None = None) -> int:
    namespace = parser().parse_args(argv)
    try:
        verification = evaluation.verify_manifest(namespace.root)
        if namespace.command == "scaffold":
            registry = machine = native = None
            if namespace.eligibility_registry is not None:
                registry, machine, native = _load_external_inputs(namespace, verification)
            evidence = scaffold_evidence(
                verification,
                registry=registry,
                machine_receipt=machine,
                native_acceptance=native,
                approved_registry_sha256=namespace.approved_registry_sha256,
                approved_machine_receipt_sha256=namespace.approved_machine_receipt_sha256,
                approved_runner_executable_sha256=namespace.approved_runner_executable_sha256,
                approved_native_evidence_sha256=namespace.approved_native_evidence_sha256,
                approved_native_executable_sha256=namespace.approved_native_executable_sha256,
                created_at=namespace.created_at,
            )
            _write_or_print(evidence, output=namespace.evidence, root=namespace.root)
            return 0
        if namespace.owner_input_dir is None:
            evidence = scaffold_evidence(
                verification,
                created_at=namespace.created_at,
                reason="owner_local_revision_inputs_required",
            )
            _write_or_print(evidence, output=namespace.evidence, root=namespace.root)
            print(
                "error: owner-local revision inputs are required; no endpoint was contacted",
                file=sys.stderr,
            )
            return 2
        try:
            registry, machine, native = _load_external_inputs(namespace, verification)
            owner_inputs = load_owner_inputs(namespace.owner_input_dir, verification)
            evidence = evidence_from_owner_inputs(
                verification,
                registry,
                machine,
                owner_inputs,
                approved_registry_sha256=namespace.approved_registry_sha256,
                approved_machine_receipt_sha256=namespace.approved_machine_receipt_sha256,
                approved_runner_executable_sha256=namespace.approved_runner_executable_sha256,
                native_acceptance=native,
                approved_native_evidence_sha256=namespace.approved_native_evidence_sha256,
                approved_native_executable_sha256=namespace.approved_native_executable_sha256,
                created_at=namespace.created_at,
            )
            validation_kwargs = {
                "approved_registry_sha256": namespace.approved_registry_sha256,
                "machine_receipt": machine,
                "approved_machine_receipt_sha256": namespace.approved_machine_receipt_sha256,
                "approved_runner_executable_sha256": namespace.approved_runner_executable_sha256,
                "native_acceptance": native,
                "approved_native_evidence_sha256": namespace.approved_native_evidence_sha256,
                "approved_native_executable_sha256": namespace.approved_native_executable_sha256,
            }
            _write_or_print(
                evidence,
                output=namespace.evidence,
                root=namespace.root,
                validation_kwargs=validation_kwargs,
            )
            return 0 if evidence["evaluation"]["all_cases_satisfied"] is True else 1  # type: ignore[index]
        except OwnerInputRequired as error:
            evidence = scaffold_evidence(
                verification,
                created_at=namespace.created_at,
                reason="owner_local_revision_inputs_incomplete",
            )
            _write_or_print(evidence, output=namespace.evidence, root=namespace.root)
            print(f"error: {error}; no endpoint was contacted", file=sys.stderr)
            return 2
        except RevisionEvaluationError as error:
            evidence = scaffold_evidence(
                verification,
                created_at=namespace.created_at,
                reason="owner_local_revision_inputs_invalid",
            )
            _write_or_print(evidence, output=namespace.evidence, root=namespace.root)
            print(f"error: {error}; no endpoint was contacted", file=sys.stderr)
            return 1
    except RevisionEvaluationError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


__all__ = [
    "CORPUS_RELATIVE",
    "EMPTY_SHA256",
    "EVIDENCE_SCHEMA",
    "EXPECTED_ARTIFACT_COUNT",
    "EligibilityCase",
    "EligibilityRegistry",
    "LOCAL_DIFF_RUNNER_SCHEMA",
    "MACHINE_RECEIPT_SCHEMA",
    "MAX_EXTERNAL_JSON_BYTES",
    "MAX_JSON_INTEGER_DIGITS",
    "MAX_METADATA_NESTING_DEPTH",
    "MAX_REVISION_CHANGES",
    "MAX_REVISION_HUNKS",
    "MAX_REVISION_OUTPUT_BYTES",
    "MAX_REVISION_RATIONALE_BYTES",
    "MAX_REVISION_REPLACEMENT_BYTES",
    "MachineReceipt",
    "NATIVE_ACCEPTANCE_SCHEMA",
    "NATIVE_ACCEPTANCE_SCHEMA_VERSION",
    "NATIVE_REQUIRED_CASE_IDS",
    "NativeAcceptance",
    "NativeAcceptanceEvidence",
    "NativePassEvidence",
    "OwnerInputRequired",
    "REASON_PATTERN",
    "REGISTRY_SCHEMA",
    "REPO",
    "REVISION_CONTRACT",
    "RevisionEvaluationError",
    "SHA256_PATTERN",
    "STABLE_ID_PATTERN",
    "TIMESTAMP_PATTERN",
    "canonical_registry_digest",
    "diff_receipt_digest",
    "evidence_from_owner_inputs",
    "load_eligibility_registry",
    "load_machine_receipt",
    "load_native_acceptance",
    "load_owner_inputs",
    "main",
    "parser",
    "scaffold_evidence",
    "validate_evidence",
    "write_evidence",
]
