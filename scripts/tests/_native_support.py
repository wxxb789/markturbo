"""Fixtures shared by the native harness unit tests; nothing here launches a UI.

It also holds the evidence-contract builder registry: one complete PASS
record per native evidence contract, walked by one parametrized suite in
`test_native_evidence.py` and imported back by each goal's test module.
"""

from __future__ import annotations

import hashlib
import struct
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from scripts.markturbo_tools.native import evidence, goal02, goal03, goal06, goal07, runtime

HASH = "a" * 64


PLAINTEXT_CREDENTIAL_KEYS = frozenset({"api-key", "translate-api-key"})


def plaintext_credential_keys(document: Any) -> frozenset[str]:
    """Every recognized plaintext credential key a parsed document carries,
    at any depth. `translate-api-key` is the legacy credential field
    `crates/mt-core/src/settings.rs` reads; `api-key` is the generic name the
    keyless-profile assertion has always rejected."""
    found: set[str] = set()
    stack: list[Any] = [document]
    while stack:
        value = stack.pop()
        if isinstance(value, dict):
            found.update(value.keys() & PLAINTEXT_CREDENTIAL_KEYS)
            stack.extend(value.values())
        elif isinstance(value, list):
            stack.extend(value)
    return frozenset(found)


def require_no_plaintext_credentials(document: Any) -> None:
    """Fail when a parsed settings document carries a plaintext credential."""
    found = plaintext_credential_keys(document)
    if found:
        raise AssertionError(f"plaintext credential keys present: {sorted(found)}")


def fingerprint(value: bytes) -> dict[str, int | str]:
    return {"byte_count": len(value), "sha256": hashlib.sha256(value).hexdigest()}


def process_context() -> dict[str, int | str]:
    return {"session_id": 7, "integrity_rid": 0x2000, "integrity": "medium"}


def environment() -> dict[str, Any]:
    return {
        "platform": "Windows 11",
        "windows_major": 10,
        "windows_minor": 0,
        "windows_build": 22631,
        "architecture": "x86_64",
        "native_machine_code": 0x8664,
        "python_pointer_bits": 64,
        "wts_state": "WTSActive",
        "active_console_session_id": 7,
        "harness_is_console_session": True,
        "input_desktop": "Default",
        "thread_desktop": "Default",
        "harness_process": process_context(),
    }


def runtime_scan(**extra: int) -> dict[str, int]:
    return {"files_scanned": 3 + sum(extra.values()), "app_logs_scanned": 1, "config_files_scanned": 1, **extra}


def case_observations(flow: str, **observations: Any) -> dict[str, Any]:
    """A passed case's common observations plus the case's own."""
    return {
        "flow": flow,
        "process_context": process_context(),
        "runtime_scan": runtime_scan(),
        **observations,
    }


def passed_evidence(
    evidence: dict[str, Any],
    observations: Callable[[str], dict[str, Any]],
    complete: Callable[[dict[str, Any], str], None],
) -> dict[str, Any]:
    """Fill a goal's new evidence as a hash-bound PASS of every case."""
    evidence["executable"].update(
        sha256=HASH,
        byte_count=1234,
        hash_verified=True,
        copied_sha256=HASH,
        copy_hash_verified=True,
        format="PE32+",
        machine="x86_64",
        machine_code=0x8664,
        optional_magic=0x20B,
    )
    evidence["environment"] = environment()
    for case in evidence["cases"]:
        case.update(status="PASS", duration_ms=1.25, observations=observations(case["id"]))
    complete(evidence, "PASS")
    return evidence


def minimal_pe(machine: int = 0x8664, magic: int = 0x20B) -> bytes:
    data = bytearray(512)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 0x3C, 0x80)
    data[0x80:0x84] = b"PE\0\0"
    struct.pack_into("<H", data, 0x84, machine)
    struct.pack_into("<H", data, 0x86, 1)
    struct.pack_into("<H", data, 0x94, 0xF0)
    struct.pack_into("<H", data, 0x98, magic)
    data[0x188:0x190] = b".text\0\0\0"
    struct.pack_into("<I", data, 0x190, 123)
    struct.pack_into("<I", data, 0x198, 512)
    struct.pack_into("<I", data, 0x1AC, 0x60000020)
    return bytes(data)


# ---------------------------------------------------------------------------
# Evidence-contract builders: one complete PASS record per goal contract.
# `test_native_evidence.py` walks `EVIDENCE_GOALS`; each goal's test module
# imports its own builder back for its goal-specific cases.
# ---------------------------------------------------------------------------

RECOVERY_SCAN = {
    "recovery_artifacts_scanned": 2,
    "canonical_recovery_records_scanned": 1,
    "recovery_leases_scanned": 1,
}
RECORD_NAME = ("a" * 64) + ".mtrecovery"


def recovery_scan(**counts: int) -> dict[str, int]:
    return {**runtime_scan(), **RECOVERY_SCAN, "files_scanned": 5, **counts}


def retired_scan() -> dict[str, int]:
    return recovery_scan(recovery_artifacts_scanned=1, canonical_recovery_records_scanned=0)


def goal02_observations(case_id: str = goal02.CASE_LIFECYCLE_SESSION) -> dict[str, Any]:
    original = fingerprint(goal02.ORIGINAL_BYTES)
    external = fingerprint(goal02.EXTERNAL_BYTES)
    cancelled = fingerprint(goal02.CANCEL_EDIT.encode("utf-8"))
    confirmed = fingerprint(goal02.CONFIRM_EDIT.encode("utf-8"))
    pointer = fingerprint(b"pointer")
    window = fingerprint(b"window")
    edited = fingerprint(b"recovered")
    return case_observations(
        goal02.CASE_FLOWS[case_id],
        external_modification_loaded_source=original,
        external_modification_rewritten_source=external,
        external_modification_cancel_editor=cancelled,
        external_modification_source_after_cancel=external,
        external_modification_cancel_kept_editor=True,
        external_modification_confirmed_editor=confirmed,
        external_modification_source_after_refused_save=external,
        external_modification_overwritten_source=confirmed,
        external_modification_conflict_ms=12.0,
        tab_close_editor=pointer,
        tab_close_source_after_cancel=confirmed,
        tab_close_saved_source=pointer,
        checkpoint_editor=edited,
        checkpoint_ms=9999.0,
        checkpoint_live_records={
            "canonical_record_count": 1,
            "canonical_records": [fingerprint(b"ciphertext")],
        },
        checkpoint_runtime_scan=recovery_scan(),
        restore_editor=edited,
        restore_ms=3.0,
        keyboard_close_source_before=pointer,
        keyboard_close_source_after=pointer,
        keyboard_close_ms=4.0,
        keyboard_close_retire_ms=1.0,
        window_close_editor=window,
        window_close_source_after_cancel=pointer,
        window_close_saved_source=window,
        process_contexts=[process_context()] * 2,
        runtime_scan=retired_scan(),
    )


def goal02_evidence(supplied: dict[str, Any] | None = None) -> dict[str, Any]:
    return passed_evidence(
        goal02.new_evidence(HASH),
        lambda case_id: supplied or goal02_observations(case_id),
        lambda value, status: runtime.complete_evidence(
            value, status, goal02.REQUIRED_CASE_IDS
        ),
    )


def goal03_complete(value: dict[str, Any], status: str) -> None:
    runtime.complete_evidence(value, status, goal03.REQUIRED_CASE_IDS)


def sample_observation() -> dict[str, int | str | dict[str, int | str]]:
    content = b"README.md\0sample\n\0"
    content_hash = hashlib.sha256(content).hexdigest()
    return {
        "sample_file_count": 1,
        "sample_home_rows": 1,
        "sample_manifest": fingerprint(b"README.md\0"),
        "sample_content": {"byte_count": len(b"sample\n"), "sha256": content_hash},
        "sample_version": content_hash[:24],
    }


def goal03_observations(case_id: str) -> dict[str, Any]:
    original = fingerprint(b"original")
    resaved = fingerprint(goal03.RESAVE_TEXT.encode("utf-8"))
    pasted = fingerprint(goal03.PASTE_TEXT.encode("utf-8"))
    return case_observations(
        goal03.CASE_FLOWS[case_id],
        welcome_recent_rows=0,
        paste_clipboard=pasted,
        paste_editor=pasted,
        overwrite_no_destination_before=original,
        overwrite_no_destination_after=original,
        overwrite_yes_destination=pasted,
        picker_focus_return_ms=420.0,
        subsequent_save_destination=resaved,
        saved_close_recent_rows=1,
        reopen_editor=resaved,
        reopen_recent_count=10,
        recents_rows=5,
        recents_disabled_rows=1,
        recents_open_tabs=1,
        recents_count_after_restart=10,
        process_contexts=[process_context()] * goal03.LAUNCH_COUNT,
        **sample_observation(),
    )


def goal03_evidence() -> dict[str, Any]:
    return passed_evidence(goal03.new_evidence(HASH), goal03_observations, goal03_complete)


GOAL06_DOCUMENT_PRINT = fingerprint(goal06.DOCUMENT_TEXT.encode("utf-8"))


def goal06_mode_of(configured_provider: bool) -> str:
    return goal06.CONFIGURED_PROVIDER_MODE if configured_provider else goal06.NOT_SET_UP_MODE


def goal06_complete(value: dict[str, Any], status: str) -> None:
    runtime.complete_evidence(value, status, goal06.CASE_IDS[value["mode"]])


def goal06_evidence(configured_provider: bool = False) -> dict[str, Any]:
    flows = goal06.CASE_FLOWS[goal06_mode_of(configured_provider)]

    def observations(case_id: str) -> dict[str, Any]:
        if configured_provider:
            own = {
                "document_consent_ms": 2100.5,
                "document_result_ms": 900.0,
                "document_source_after": GOAL06_DOCUMENT_PRINT,
                "document_close_ms": 40.0,
                "selection_consent_ms": 2200.0,
                "selection_result_ms": 950.0,
                "selection_source_after": GOAL06_DOCUMENT_PRINT,
                "clean_close_ms": 300.0,
            }
        else:
            own = {
                "shortcut_diagnostic_ms": 120,
                "shortcut_source_after": GOAL06_DOCUMENT_PRINT,
                "clean_close_ms": 250.0,
            }
        return case_observations(flows[case_id], source_before=GOAL06_DOCUMENT_PRINT, **own)

    return passed_evidence(
        goal06.new_evidence(HASH, configured_provider), observations, goal06_complete
    )


GOAL07_PIXEL_CELL_RESULTS = [True] * (len(goal07.FIXTURE_ATTEMPT_SOURCE) + 3)
GOAL07_REQUIRED_CELL_RESULTS = GOAL07_PIXEL_CELL_RESULTS[:-1]


def goal07_observations(case_id: str = goal07.CASE_REVISION_SESSION) -> dict[str, Any]:
    return case_observations(
        goal07.CASE_FLOWS[case_id],
        **goal07.expected_observations(),
        web_security_cell_results=list(GOAL07_PIXEL_CELL_RESULTS),
        provider_request_count=goal07.EXPECTED_REQUEST_COUNT,
    )


def goal07_evidence() -> dict[str, Any]:
    return passed_evidence(goal07.new_evidence(HASH), goal07_observations, goal07.complete_evidence)


@dataclass(frozen=True)
class EvidenceGoal:
    """One native evidence contract and its complete PASS builder."""

    name: str
    contract: evidence.EvidenceContract
    build: Callable[[], dict[str, Any]]


EVIDENCE_GOALS = (
    EvidenceGoal("goal-02", goal02.CONTRACT, goal02_evidence),
    EvidenceGoal("goal-03", goal03.CONTRACT, goal03_evidence),
    EvidenceGoal(
        "goal-06 fresh endpoint",
        goal06.CONTRACTS[goal06.NOT_SET_UP_MODE],
        goal06_evidence,
    ),
    EvidenceGoal(
        "goal-06 configured provider",
        goal06.CONTRACTS[goal06.CONFIGURED_PROVIDER_MODE],
        lambda: goal06_evidence(True),
    ),
    EvidenceGoal("goal-07", goal07.CONTRACT, goal07_evidence),
)
