"""Offline Goal 06 Review evaluation metadata and evidence tooling.

This module deliberately has no HTTP, model SDK, or subprocess dependency. It
verifies the immutable checked-in corpus and turns owner-local, metadata-only
judgments into a content-free evidence record. A missing or invalid owner
input is represented as a blocked scaffold; the tool never invents model
responses or threshold results.
"""

from __future__ import annotations

import argparse
import json
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path

from .corpus import (
    APPROVED_MANIFEST_SHA256,
    ArtifactMetadata,
    CORPUS_RELATIVE,
    CORPUS_VERSION,
    EvaluationError,
    EXPECTED_ARTIFACT_COUNT,
    EXPECTED_SCORING_ITEM_COUNT,
    is_within,
    MANIFEST_RELATIVE,
    MANIFEST_SCHEMA,
    ManifestEntry,
    ManifestVerification,
    REPO,
    SHA256_PATTERN,
    verify_manifest,
)
from .evidence import (
    ARTIFACT_ID_PATTERN,
    evidence_from_owner_inputs,
    EVIDENCE_SCHEMA,
    ITEM_ID_PATTERN,
    load_owner_inputs,
    MAX_FALSE_SOURCE_ANCHOR_COUNT,
    MAX_MATERIALLY_MISLEADING_COUNT,
    MAX_QUESTION_COUNT,
    MIN_SURFACED_ITEM_COUNT,
    MIN_USEFUL_COUNT,
    MODEL_ID_PATTERN,
    OwnerInputRequired,
    REFERENCE_MODEL_REPORTED_ID,
    scaffold_evidence,
    TIMESTAMP_PATTERN,
    validate_evidence,
    write_evidence,
)


def _print_json(value: Mapping[str, object]) -> None:
    print(json.dumps(value, indent=2, sort_keys=True))


def _emit_evidence(value: Mapping[str, object], output: Path | None, root: Path) -> None:
    if output is None:
        _print_json(value)
    else:
        write_evidence(output, value, root=root)


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(
        prog="evaluation",
        description="Verify Goal 06's offline corpus and create content-free evaluation evidence.",
    )
    subcommands = result.add_subparsers(dest="command", required=True)

    verify = subcommands.add_parser(
        "verify-manifest",
        help="Verify evaluation/goal-01/MANIFEST.sha256 and print artifact metadata.",
    )
    verify.add_argument("--root", type=Path, default=REPO, help=argparse.SUPPRESS)
    verify.add_argument("--json", action="store_true", help="print machine-readable metadata")

    scaffold = subcommands.add_parser(
        "scaffold",
        help="Create a fail-closed 12-artifact owner-input scaffold.",
    )
    scaffold.add_argument("--root", type=Path, default=REPO, help=argparse.SUPPRESS)
    scaffold.add_argument("--evidence", type=Path, help="write JSON evidence to this path")
    scaffold.add_argument("--created-at", help=argparse.SUPPRESS)

    record = subcommands.add_parser(
        "record",
        help="Record owner-local metadata judgments; never contacts a model endpoint.",
    )
    record.add_argument("--root", type=Path, default=REPO, help=argparse.SUPPRESS)
    record.add_argument(
        "--owner-input-dir",
        type=Path,
        help="directory containing one metadata-only JSON file per artifact",
    )
    record.add_argument("--evidence", type=Path, help="write JSON evidence to this path")
    record.add_argument("--created-at", help=argparse.SUPPRESS)
    return result


def main(argv: Sequence[str] | None = None) -> int:
    namespace = parser().parse_args(argv)
    try:
        verification = verify_manifest(namespace.root)
        if namespace.command == "verify-manifest":
            _print_json(verification.evidence())
            return 0
        if namespace.command == "scaffold":
            evidence = scaffold_evidence(verification, created_at=namespace.created_at)
            _emit_evidence(evidence, namespace.evidence, namespace.root)
            return 0

        if namespace.owner_input_dir is None:
            evidence = scaffold_evidence(verification, created_at=namespace.created_at)
            _emit_evidence(evidence, namespace.evidence, namespace.root)
            print("error: owner-local response inputs are required; no endpoint was contacted", file=sys.stderr)
            return 2
        try:
            owner_inputs = load_owner_inputs(
                namespace.owner_input_dir,
                verification,
            )
            evidence = evidence_from_owner_inputs(verification, owner_inputs, created_at=namespace.created_at)
        except OwnerInputRequired as error:
            evidence = scaffold_evidence(
                verification,
                created_at=namespace.created_at,
                reason="owner_local_response_inputs_incomplete",
            )
            _emit_evidence(evidence, namespace.evidence, namespace.root)
            print(f"error: {error}; no endpoint was contacted", file=sys.stderr)
            return 2
        except EvaluationError as error:
            evidence = scaffold_evidence(
                verification,
                created_at=namespace.created_at,
                reason="owner_local_response_inputs_invalid",
            )
            _emit_evidence(evidence, namespace.evidence, namespace.root)
            print(f"error: {error}; no endpoint was contacted", file=sys.stderr)
            return 1
        _emit_evidence(evidence, namespace.evidence, namespace.root)
        return 0
    except EvaluationError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1


__all__ = [
    "APPROVED_MANIFEST_SHA256",
    "ARTIFACT_ID_PATTERN",
    "ArtifactMetadata",
    "CORPUS_RELATIVE",
    "CORPUS_VERSION",
    "EvaluationError",
    "evidence_from_owner_inputs",
    "EVIDENCE_SCHEMA",
    "EXPECTED_ARTIFACT_COUNT",
    "EXPECTED_SCORING_ITEM_COUNT",
    "is_within",
    "ITEM_ID_PATTERN",
    "load_owner_inputs",
    "main",
    "MANIFEST_RELATIVE",
    "MANIFEST_SCHEMA",
    "ManifestEntry",
    "ManifestVerification",
    "MAX_FALSE_SOURCE_ANCHOR_COUNT",
    "MAX_MATERIALLY_MISLEADING_COUNT",
    "MAX_QUESTION_COUNT",
    "MIN_SURFACED_ITEM_COUNT",
    "MIN_USEFUL_COUNT",
    "MODEL_ID_PATTERN",
    "OwnerInputRequired",
    "parser",
    "REFERENCE_MODEL_REPORTED_ID",
    "REPO",
    "scaffold_evidence",
    "SHA256_PATTERN",
    "TIMESTAMP_PATTERN",
    "validate_evidence",
    "verify_manifest",
    "write_evidence",
]
