"""Goal 07 observation schema, transport accounting, and artifact scans."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from . import evidence
from . import goal07_provider as provider_fixtures
from .evidence import leak_codes
from .goal07_fixture import DOCUMENT_SENTINEL
from .runtime import (
    INTEGRITY_NAMES,
    complete_evidence as complete_evidence_envelope,
)
from .win32 import PROCESS_IMAGE_FACT_CATEGORIES, WINDOW_FACT_CATEGORIES


SCHEMA = "markturbo.goal-07-native-acceptance"


TRANSPORT_KEYS = frozenset({"mode", "provider", "deterministic", "request_count"})


CASE_REVISION_SESSION = "revision_session"
CASE_FLOWS = {
    CASE_REVISION_SESSION: (
        "one launch on sandbox fixture: script effect, completed network probes with zero contacts "
        "and blocked navigation -> "
        "one Review and Revision -> "
        "Accept, Reject, Undo, Copy -> an edit over the open hunk offers no Accept "
        "-> Done; Undo after a write, every hunk accepted and "
        "frontmatter, fence and link anchoring are proven headless"
    ),
}
REQUIRED_CASE_IDS = tuple(CASE_FLOWS)
PHASES = ("web_security", "decisions")
EXPECTED_REQUEST_COUNT = 2


NETWORK_OBSERVATION_KEYS = frozenset(
    {"web_security_tcp_contact_count", "web_security_udp_contact_count"}
)

SAFE_STRINGS = frozenset(CASE_FLOWS.values()) | INTEGRITY_NAMES
FINGERPRINT_OBSERVATION_KEYS = frozenset(
    {
        "web_security_disk_before",
        "decisions_proposal_after",
        "decisions_editor_proposed",
        "decisions_editor_one_accepted",
        "decisions_clipboard_copied",
        "decisions_editor_stale",
        "decisions_disk_after",
    }
)
OBSERVATION_KEYS = (
    FINGERPRINT_OBSERVATION_KEYS
    | NETWORK_OBSERVATION_KEYS
    | {
        "web_security_cell_results",
        "web_security_navigation_assigned_observed",
        "web_security_post_navigation_cell_results",
        "web_security_window_count",
        "provider_request_count",
    }
)
# Recorded only when the visible window set is not exactly the main window,
# so a PASS never carries it.
EXTRA_WINDOW_OBSERVATION_KEY = "web_security_extra_windows"
REQUIRED_OBSERVATIONS = {CASE_REVISION_SESSION: OBSERVATION_KEYS}


# Extra-window diagnostics: the window category and the process-image
# category (`win32.window_facts`), the main window's ownership, and nothing
# else. A raw class name or image path never reaches evidence, and a window
# title is never read, because it can contain a document name.
EXTRA_WINDOW_KEYS = frozenset({"category", "owned_by_main", "process_image"})


def validate_extra_windows(value: Any) -> None:
    if not isinstance(value, list):
        raise ValueError("invalid extra-window observations")
    for fact in value:
        if not isinstance(fact, dict) or set(fact) != EXTRA_WINDOW_KEYS:
            raise ValueError("invalid extra-window observations")
        category = fact["category"]
        if not isinstance(category, str) or category not in WINDOW_FACT_CATEGORIES:
            raise ValueError("invalid extra-window category")
        if type(fact["owned_by_main"]) is not bool:
            raise ValueError("invalid extra-window owner")
        process_image = fact["process_image"]
        if not isinstance(process_image, str) or process_image not in PROCESS_IMAGE_FACT_CATEGORIES:
            raise ValueError("invalid extra-window process image")


def _request_count(evidence: dict[str, Any]) -> int:
    count = 0
    for case in evidence.get("cases", ()):
        observations = case.get("observations") if isinstance(case, dict) else None
        if not isinstance(observations, dict) or "provider_request_count" not in observations:
            continue
        observed = observations["provider_request_count"]
        if not isinstance(observed, int) or isinstance(observed, bool) or observed < 0:
            raise ValueError("invalid provider request count")
        count += observed
    return count


def finalize_evidence(evidence: dict[str, Any]) -> None:
    request_count = _request_count(evidence)
    transport = evidence.get("transport")
    if not isinstance(transport, dict):
        raise ValueError("invalid loopback transport evidence")
    transport["request_count"] = request_count


def complete_evidence(evidence: dict[str, Any], status: str) -> None:
    finalize_evidence(evidence)
    complete_evidence_envelope(evidence, status, REQUIRED_CASE_IDS)


def validate_transport(evidence: dict[str, Any]) -> None:
    transport = evidence["transport"]
    if (
        not isinstance(transport, dict)
        or set(transport) != TRANSPORT_KEYS
        or transport.get("mode") != "keyless_loopback"
        or transport.get("provider") != "openai-responses"
        or transport.get("deterministic") is not True
        or not isinstance(transport.get("request_count"), int)
        or isinstance(transport.get("request_count"), bool)
        or transport["request_count"] < 0
    ):
        raise ValueError("invalid loopback transport evidence")
    if isinstance(evidence.get("cases"), list) and transport["request_count"] != _request_count(
        evidence
    ):
        raise ValueError("top-level transport request count is not synchronized")


def validate_runtime_scan(value: Any) -> None:
    evidence.validate_runtime_scan(value, require_config=True)


def validate_extra_window_count(observations: dict[str, Any], reason: str | None) -> None:
    """A window count that disagrees with the extra-window list is invalid
    even when each part alone is well-formed; a FAIL record may omit the
    count (the list itself fails the case), but never contradict it.

    The main window can itself be missing from the visible list, so the
    count is the extras plus zero or one main window. A record with only the
    main window visible would have passed the collector's count check, so it
    can never be the state a window-count failure records."""
    windows = observations.get(EXTRA_WINDOW_OBSERVATION_KEY)
    if not isinstance(windows, list):
        return
    count = observations.get("web_security_window_count")
    if count is None:
        return
    if count not in (len(windows), len(windows) + 1):
        raise ValueError("extra-window count does not match the window count")
    if reason == "APP_WINDOW_COUNT_UNEXPECTED" and count == 1 and not windows:
        raise ValueError("a window-count failure cannot observe the main window alone")


def scan_case_artifacts(case_root: Path, ephemeral_credential: str) -> dict[str, Any]:
    return evidence.scan_case_artifacts(
        case_root,
        {
            **leak_codes("DOCUMENT_SENTINEL", DOCUMENT_SENTINEL),
            **leak_codes("EPHEMERAL_CREDENTIAL", ephemeral_credential),
            **leak_codes("ANSWER_SENTINEL", provider_fixtures.ANSWER_SENTINEL),
            **leak_codes("RAW_RESPONSE_SENTINEL", provider_fixtures.RAW_RESPONSE_SENTINEL),
        },
        require_config=True,
    )
