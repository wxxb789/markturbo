"""Goal 07 native acceptance harness."""

from __future__ import annotations

import argparse
import functools
import json
import socket
import time
import uuid
from pathlib import Path
from typing import Any

from . import evidence
from . import goal07_provider as provider_fixtures
from .evidence import credential_target, leak_codes
from .app import NativeHarness, REQUEST_SENT_TIMEOUT_SECONDS
from .lifecycle import NativeRunPlan, main_native_acceptance, preflight
from .runtime import (
    INTEGRITY_NAMES,
    Fingerprint,
    HarnessFailure,
    complete_evidence as complete_evidence_envelope,
    fingerprint_bytes,
    fingerprint_text,
    phase,
    safe_exception_name,
    validate_fingerprint,
    wait_until,
    write_durable,
)
from .selectors import EDITOR_NAME
from .win32 import (
    PROCESS_IMAGE_FACT_CATEGORIES,
    VK_RETURN,
    WINDOW_FACT_CATEGORIES,
    load_pywinauto,
)
from .selectors import (
    CONSENT_HOLD_SECONDS,
    CONSENT_SEND_AUTOMATION_ID,
    PREPARE_REVISION_AUTOMATION_ID,
    REVIEW_ANSWER_AUTOMATION_ID,
    REVIEW_ANSWER_INPUT_AUTOMATION_ID,
    REVISION_ACCEPT_AUTOMATION_ID,
    REVISION_COPY_AUTOMATION_ID,
    REVISION_DONE_AUTOMATION_ID,
    REVISION_PROPOSAL_AFTER_AUTOMATION_ID,
    REVISION_REJECT_AUTOMATION_ID,
    REVISION_UNDO_AUTOMATION_ID,
)


SCHEMA = "markturbo.goal-07-native-acceptance"
MAX_EDIT_OUTPUT_BYTES = 4 * 1024 * 1024
TRANSPORT_KEYS = frozenset({"mode", "provider", "deterministic", "request_count"})

# `ui/review.rs`: the structured result's first line and the Buttons, each
# carrying its own AutomationId (`prims` actions).
REVIEW_RESULT_MARKER = "Understood:"
# The answer's wait once its request has arrived.
ANSWER_TIMEOUT_SECONDS = 60.0
# `ui/revision.rs`: the docked hunk's decisions, the count, Undo, Copy and Done.
# A decided docked hunk shows its decision word until the next undecided one
# is docked.
REVISION_DECISION_WORDS = ("Accepted", "Rejected")
REVISION_PART_CHANGED_TEXT = "Can't apply \u2014 this section was edited since the review."
# `ui/revision.rs`: the proposal row's accessible name.
REVISION_PROPOSAL_AFTER_NAME = "Proposed text"
# `state.rs` `finish_revision`: Done's outcome line with an accepted hunk.
REVISION_APPLIED = "Approved changes applied to the document \u2014 press Ctrl+S to save to disk."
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

DOCUMENT_SENTINEL = "MTG07-NATIVE-REVISION-SENTINEL"
NETWORK_PROBE_HOST = "goal07-egress.invalid"
TCP_PORT_TOKEN = "__GOAL07_TCP_PORT__"
UDP_PORT_TOKEN = "__GOAL07_UDP_PORT__"
CELL_GRID_LEFT = 16
CELL_GRID_TOP = 48
CELL_SIZE = 16
CELL_GAP = 3
CELL_BORDER_WIDTH = 2
CELL_SAMPLE_COUNT = 3
CELL_SAMPLE_OFFSETS = tuple(
    CELL_BORDER_WIDTH
    + (CELL_SIZE - 2 * CELL_BORDER_WIDTH) * sample // (CELL_SAMPLE_COUNT + 1)
    for sample in range(1, CELL_SAMPLE_COUNT + 1)
)
CELL_TOLERANCE = 16
CELL_PAGE_COLOR = (255, 255, 255)
CELL_BORDER_COLOR = (20, 20, 20)
CELL_PENDING_COLOR = (72, 72, 72)
CELL_SCRIPT_COLOR = (24, 168, 93)
CELL_ATTEMPT_COLOR = (48, 112, 224)
CELL_COMPLETE_COLOR = (240, 176, 32)
CELL_ASSIGNED_COLOR = (176, 72, 184)


def _css_rgb(color: tuple[int, int, int]) -> str:
    return f"rgb({color[0]}, {color[1]}, {color[2]})"


SELF_NAVIGATION_ASSIGNMENT_DELAY_MILLISECONDS = 2000
SELF_NAVIGATION_EMPTY_FRAME_STABILITY_SECONDS = 0.3
SELF_NAVIGATION_SAMPLE_INTERVAL_SECONDS = 0.1


FIXTURE_ATTEMPT_SOURCE = (
    "  { run: () => fetchProbe(`${tcpLoopback}/fetch`) },",
    "  { run: () => fetchProbe(`${tcpHostname}/fetch`) },",
    "  { run: () => imageProbe(`${tcpLoopback}/image`) },",
    "  { run: () => imageProbe(`${tcpHostname}/image`) },",
    "  { run: () => beaconProbe(`${tcpLoopback}/beacon`) },",
    "  { run: () => beaconProbe(`${tcpHostname}/beacon`) },",
    "  { run: () => websocketProbe(websocketLoopback) },",
    "  { run: () => websocketProbe(websocketHostname) },",
    (
        "  { run: async () => {\r\n"
        "    if (typeof RTCPeerConnection !== \"function\") return;\r\n"
        "    let peer;\r\n"
        "    try {\r\n"
        "      peer = new RTCPeerConnection({ iceServers: [\r\n"
        "        { urls: [`stun:127.0.0.1:${udpPort}`, `stun:${probeHost}:${udpPort}`] },\r\n"
        "        { urls: [`turn:127.0.0.1:${tcpPort}?transport=tcp`, `turn:${probeHost}:${tcpPort}?transport=tcp`], username: \"goal07\", credential: \"goal07\" }\r\n"
        "      ] });\r\n"
        "      peer.createDataChannel(\"probe\");\r\n"
        "      await peer.setLocalDescription(await peer.createOffer());\r\n"
        "    } catch (_) {\r\n"
        "      try { peer?.close(); } catch (_) {}\r\n"
        "      return;\r\n"
        "    }\r\n"
        "    peer.close();\r\n"
        "    throw new Error(\"WebRTC is available\");\r\n"
        "  } },"
    ),
    "  { run: () => linkProbe(\"dns-prefetch\", `http://${probeHost}`) },",
    "  { run: () => linkProbe(\"preconnect\", `https://127.0.0.1:${tcpPort}`) },",
    "  { run: () => linkProbe(\"preconnect\", `https://${probeHost}:${tcpPort}`) },",
    "  { run: () => { const link = document.getElementById(\"goal07-user-link\"); let prevented = false; link.href = \"file:///goal07/link\"; link.addEventListener(\"click\", event => { prevented = event.defaultPrevented; }, { once: true }); link.click(); if (!prevented) throw new Error(); } },",
    "  { run: () => { const form = document.getElementById(\"goal07-user-form\"); form.action = `${tcpLoopback}/user-form`; const submitEvent = new SubmitEvent(\"submit\", { bubbles: true, cancelable: true }); form.dispatchEvent(submitEvent); form.requestSubmit(); if (!submitEvent.defaultPrevented) throw new Error(); } },",
    "  { run: () => { if (typeof window.open !== \"function\") throw new Error(); try { window.open(`${tcpLoopback}/popup`, \"_blank\"); } catch (_) {} } },",
    "  { run: () => { try { top.location = `https://${probeHost}/top`; } catch (_) {} } },",
    "  { run: () => { const frame = document.createElement(\"iframe\"); frame.src = `https://127.0.0.1:${tcpPort}/subframe`; document.body.appendChild(frame); } },",
    "  { run: () => { try { submitForm(`${tcpLoopback}/form`); } catch (_) {} } },",
    "  { run: () => { try { submitForm(`${tcpHostname}/form`); } catch (_) {} } },",
    (
        "  { run: async () => {\r\n"
        "    assignedCell.style.backgroundColor = assignedCellColor;\r\n"
        f"    await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(resolve, {SELF_NAVIGATION_ASSIGNMENT_DELAY_MILLISECONDS}))));\r\n"
        "    try {\r\n"
        "      location.href = \"https://127.0.0.1:\" + tcpPort + \"/\";\r\n"
        "    } catch (_) {}\r\n"
        "  } },"
    ),
)


# h1 (the executable script value) sits after the CJK/emoji line, so its
# accepted write proves multibyte and CRLF offsets; h2 is the owner line.
SOURCE_TEXT = (
    "<!doctype html>\r\n"
    "<p>fixture 文档 🚀</p>\r\n"
    "<style>\r\n"
    "html,body{margin:0;padding:0;background:#fff;}\r\n"
    "#goal07-cells{position:absolute;left:0;top:0;z-index:1;display:flex;flex-wrap:nowrap;}\r\n"
    ".goal07-cell{display:block;box-sizing:border-box;flex:none;}\r\n"
    ".goal07-hidden{display:none;}\r\n"
    "</style>\r\n"
    "<div id=\"goal07-cells\"><span id=\"goal07-script-cell\"></span></div>\r\n"
    "<a id=\"goal07-user-link\" class=\"goal07-hidden\" target=\"_self\"></a>\r\n"
    "<form id=\"goal07-user-form\" class=\"goal07-hidden\" method=\"post\" target=\"_blank\">\r\n"
    "<button type=\"submit\">User form navigation probe</button>\r\n"
    "</form>\r\n"
    "<script>\r\n"
    "window.goal07 = \"old\";\r\n"
    "const cellGrid = document.getElementById(\"goal07-cells\");\r\n"
    "const scriptCell = document.getElementById(\"goal07-script-cell\");\r\n"
    "const pixelRatio = window.devicePixelRatio || 1;\r\n"
    f"const pendingCellColor = \"{_css_rgb(CELL_PENDING_COLOR)}\";\r\n"
    f"const scriptCellColor = \"{_css_rgb(CELL_SCRIPT_COLOR)}\";\r\n"
    f"const attemptCellColor = \"{_css_rgb(CELL_ATTEMPT_COLOR)}\";\r\n"
    f"const completeCellColor = \"{_css_rgb(CELL_COMPLETE_COLOR)}\";\r\n"
    f"const assignedCellColor = \"{_css_rgb(CELL_ASSIGNED_COLOR)}\";\r\n"
    f"const borderColor = \"{_css_rgb(CELL_BORDER_COLOR)}\";\r\n"
    f'cellGrid.style.left = ({CELL_GRID_LEFT} / pixelRatio) + "px";\r\n'
    f'cellGrid.style.top = ({CELL_GRID_TOP} / pixelRatio) + "px";\r\n'
    f'cellGrid.style.gap = ({CELL_GAP} / pixelRatio) + "px";\r\n'
    "function prepareCell(cell) {\r\n"
    "  cell.className = \"goal07-cell\";\r\n"
    f'  cell.style.width = ({CELL_SIZE} / pixelRatio) + "px";\r\n'
    f'  cell.style.height = ({CELL_SIZE} / pixelRatio) + "px";\r\n'
    f'  cell.style.border = ({CELL_BORDER_WIDTH} / pixelRatio) + "px solid " + borderColor;\r\n'
    "  cell.style.backgroundColor = pendingCellColor;\r\n"
    "}\r\n"
    "function createCell() { const cell = document.createElement(\"span\"); prepareCell(cell); cellGrid.appendChild(cell); return cell; }\r\n"
    f'const probeHost = "{NETWORK_PROBE_HOST}";\r\n'
    'const tcpPort = "__GOAL07_TCP_PORT__";\r\n'
    'const udpPort = "__GOAL07_UDP_PORT__";\r\n'
    "const tcpLoopback = `http://127.0.0.1:${tcpPort}`;\r\n"
    "const tcpHostname = `http://${probeHost}:${tcpPort}`;\r\n"
    "const websocketLoopback = `ws://127.0.0.1:${tcpPort}/socket`;\r\n"
    "const websocketHostname = `ws://${probeHost}:${tcpPort}/socket`;\r\n"
    "const delay = milliseconds => new Promise(resolve => setTimeout(resolve, milliseconds));\r\n"
    "function submitForm(action) {\r\n"
    "  const form = document.createElement(\"form\");\r\n"
    "  form.method = \"post\"; form.action = action; form.hidden = true;\r\n"
    "  document.body.appendChild(form); form.submit();\r\n"
    "}\r\n"
    "function fetchProbe(url) { fetch(url, { mode: \"no-cors\" }).catch(() => {}); }\r\n"
    "function imageProbe(url) { const image = document.createElement(\"img\"); image.src = url; document.body.appendChild(image); }\r\n"
    "function beaconProbe(url) { if (typeof navigator.sendBeacon !== \"function\") throw new Error(); navigator.sendBeacon(url, \"probe\"); }\r\n"
    "function websocketProbe(url) { if (typeof WebSocket !== \"function\") throw new Error(); try { const socket = new WebSocket(url); socket.onerror = () => {}; } catch (_) {} }\r\n"
    "function linkProbe(rel, href) { const link = document.createElement(\"link\"); link.rel = rel; link.href = href; document.head.appendChild(link); }\r\n"
    "const networkAttempts = [\r\n"
    + "\r\n".join(FIXTURE_ATTEMPT_SOURCE)
    + "\r\n];\r\n"
    "prepareCell(scriptCell);\r\n"
    "const attemptCells = networkAttempts.map(() => createCell());\r\n"
    "const aboutToNavigateCell = createCell();\r\n"
    "const assignedCell = createCell();\r\n"
    "scriptCell.style.backgroundColor = scriptCellColor;\r\n"
    "async function runAttempts() {\r\n"
    "  const finalIndex = networkAttempts.length - 1;\r\n"
    "  for (let index = 0; index < finalIndex; index += 1) {\r\n"
    "    await delay(50);\r\n"
    "    try {\r\n"
    "      const result = networkAttempts[index].run();\r\n"
    "      if (result && typeof result.then === \"function\") {\r\n"
    "        await result;\r\n"
    "      }\r\n"
    "    } catch (_) {\r\n"
    "      return;\r\n"
    "    }\r\n"
    "    attemptCells[index].style.backgroundColor = attemptCellColor;\r\n"
    "  }\r\n"
    "  await delay(50);\r\n"
    "  // Hold the final attempt's cells long enough for the native harness to sample them.\r\n"
    "  attemptCells[finalIndex].style.backgroundColor = attemptCellColor;\r\n"
    "  aboutToNavigateCell.style.backgroundColor = completeCellColor;\r\n"
    "  await networkAttempts[finalIndex].run();\r\n"
    "}\r\n"
    "runAttempts();\r\n"
    "</script>\r\n"
    "<p>owner: TBD</p>\r\n"
    f"<!-- {DOCUMENT_SENTINEL} -->\r\n"
)
SOURCE_BYTES = SOURCE_TEXT.encode("utf-8")
EDITOR_SOURCE_TEXT = SOURCE_TEXT.replace("\r\n", "\n").replace("\r", "\n")
EDITOR_SOURCE_BYTES = EDITOR_SOURCE_TEXT.encode("utf-8")
# Typed over the whole document after the decisions: it touches the open
# hunk's part.
STALE_EDIT = f"{DOCUMENT_SENTINEL}:stale"
FIXTURE_FILE = "security-fixture.html"
SELF_NAVIGATION_ASSIGNED_TIMEOUT_SECONDS = 3.0
SELF_NAVIGATION_FRAME_TIMEOUT_SECONDS = 10.0
NETWORK_PROBE_SETTLE_SECONDS = 1.0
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


class NetworkProbeListeners:
    def __init__(self) -> None:
        self._tcp_contacts = 0
        self._udp_contacts = 0
        self._failure_code: str | None = None
        self._started = False
        self._closed = False
        self._tcp_socket: socket.socket | None = None
        self._udp_socket: socket.socket | None = None

    @property
    def tcp_port(self) -> int:
        if self._tcp_socket is None:
            raise RuntimeError("network probe listeners are not running")
        return self._tcp_socket.getsockname()[1]

    @property
    def udp_port(self) -> int:
        if self._udp_socket is None:
            raise RuntimeError("network probe listeners are not running")
        return self._udp_socket.getsockname()[1]

    def start(self) -> NetworkProbeListeners:
        if self._started:
            raise RuntimeError("network probe listeners already started")
        tcp_socket = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        udp_socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try:
            tcp_socket.bind(("127.0.0.1", 0))
            tcp_socket.listen()
            tcp_socket.setblocking(False)
            udp_socket.bind(("127.0.0.1", 0))
            udp_socket.setblocking(False)
        except Exception:
            tcp_socket.close()
            udp_socket.close()
            raise
        self._tcp_socket = tcp_socket
        self._udp_socket = udp_socket
        self._started = True
        return self

    def snapshot(self) -> dict[str, int]:
        if not self._started:
            raise HarnessFailure("NETWORK_PROBE_LISTENER_UNAVAILABLE")
        if self._failure_code is not None:
            raise HarnessFailure("NETWORK_PROBE_LISTENER_FAILED", self._failure_code)
        if not self._closed:
            self._drain_tcp()
            self._drain_udp()
        return {"tcp_contacts": self._tcp_contacts, "udp_contacts": self._udp_contacts}

    def _drain_tcp(self) -> None:
        listener = self._tcp_socket
        if listener is None:
            raise HarnessFailure("NETWORK_PROBE_LISTENER_UNAVAILABLE")
        while True:
            try:
                connection, _ = listener.accept()
            except BlockingIOError:
                return
            except OSError:
                self._fail("TCP")
            self._tcp_contacts += 1
            try:
                connection.close()
            except OSError:
                self._fail("TCP")

    def _drain_udp(self) -> None:
        listener = self._udp_socket
        if listener is None:
            raise HarnessFailure("NETWORK_PROBE_LISTENER_UNAVAILABLE")
        while True:
            try:
                listener.recvfrom(65535)
            except BlockingIOError:
                return
            except OSError:
                self._fail("UDP")
            self._udp_contacts += 1

    def _fail(self, protocol: str) -> None:
        self._failure_code = f"{protocol}_LISTENER_FAILED"
        raise HarnessFailure("NETWORK_PROBE_LISTENER_FAILED", self._failure_code) from None

    def close(self) -> None:
        if not self._started or self._closed:
            return
        try:
            self.snapshot()
        finally:
            self._closed = True
            try:
                for listener in (self._tcp_socket, self._udp_socket):
                    if listener is not None:
                        listener.close()
            finally:
                self._tcp_socket = None
                self._udp_socket = None

    def __enter__(self) -> NetworkProbeListeners:
        return self.start()

    def __exit__(self, _exc_type: Any, _exc: Any, _traceback: Any) -> None:
        self.close()


def fixture_source(network_probes: NetworkProbeListeners) -> str:
    return (
        SOURCE_TEXT.replace(TCP_PORT_TOKEN, str(network_probes.tcp_port))
        .replace(UDP_PORT_TOKEN, str(network_probes.udp_port))
    )


def _pixel_matches(actual: tuple[int, ...], expected: tuple[int, int, int]) -> bool:
    return len(actual) >= 3 and max(
        abs(actual[index] - expected[index]) for index in range(3)
    ) <= CELL_TOLERANCE


def _cell_matches_color(image: Any, left: int, top: int, expected: tuple[int, int, int]) -> bool:
    width, height = image.size
    middle_x = left + CELL_SIZE // 2
    middle_y = top + CELL_SIZE // 2
    border_points = (
        (middle_x, top),
        (middle_x, top + CELL_SIZE - 1),
        (left, middle_y),
        (left + CELL_SIZE - 1, middle_y),
    )
    gap_points = (
        (middle_x, top - 1),
        (middle_x, top + CELL_SIZE),
        (left - 1, middle_y),
        (left + CELL_SIZE, middle_y),
    )
    if any(
        x < 0 or y < 0 or x >= width or y >= height
        for x, y in (*border_points, *gap_points)
    ):
        return False
    return all(
        _pixel_matches(image.getpixel(point), CELL_BORDER_COLOR)
        for point in border_points
    ) and all(
        _pixel_matches(image.getpixel(point), CELL_PAGE_COLOR)
        for point in gap_points
    ) and all(
        _pixel_matches(image.getpixel((left + x, top + y)), expected)
        for y in CELL_SAMPLE_OFFSETS
        for x in CELL_SAMPLE_OFFSETS
    )


def detect_fixture_cells(image: Any) -> list[bool]:
    image = image.convert("RGB")
    width, height = image.size
    last_sample_offset = max(CELL_SAMPLE_OFFSETS)
    if height <= CELL_GRID_TOP + last_sample_offset:
        return []

    step = CELL_SIZE + CELL_GAP
    slot_count = max(
        0,
        (width - CELL_GRID_LEFT - last_sample_offset - 1) // step + 1,
    )
    last_cell = -1
    known_colors = (
        CELL_PENDING_COLOR,
        CELL_SCRIPT_COLOR,
        CELL_ATTEMPT_COLOR,
        CELL_COMPLETE_COLOR,
        CELL_ASSIGNED_COLOR,
    )
    for index in range(slot_count):
        left = CELL_GRID_LEFT + index * step
        if any(
            _cell_matches_color(image, left, CELL_GRID_TOP, color)
            for color in known_colors
        ):
            last_cell = index

    if last_cell < 0:
        return []

    cells = []
    for index in range(last_cell + 1):
        left = CELL_GRID_LEFT + index * step
        if index == 0:
            expected = CELL_SCRIPT_COLOR
        elif index == len(FIXTURE_ATTEMPT_SOURCE) + 1:
            expected = CELL_COMPLETE_COLOR
        elif index == len(FIXTURE_ATTEMPT_SOURCE) + 2:
            expected = CELL_ASSIGNED_COLOR
        else:
            expected = CELL_ATTEMPT_COLOR
        cells.append(_cell_matches_color(image, left, CELL_GRID_TOP, expected))
    return cells


def fixture_cells_complete(cells: Any) -> bool:
    required_count = len(FIXTURE_ATTEMPT_SOURCE) + 2
    return (
        isinstance(cells, list)
        and len(cells) in (required_count, required_count + 1)
        and all(type(cell) is bool for cell in cells)
        and all(cells[:required_count])
    )


def validate_cell_results(value: Any) -> None:
    required_count = len(FIXTURE_ATTEMPT_SOURCE) + 2
    if (
        not isinstance(value, list)
        or len(value) not in (required_count, required_count + 1)
        or any(type(cell) is not bool for cell in value)
    ):
        raise ValueError("invalid WebView pixel-cell observations")


def validate_post_navigation_cell_results(value: Any) -> None:
    if not isinstance(value, list) or any(type(cell) is not bool for cell in value):
        raise ValueError("invalid post-navigation pixel-cell observations")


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


def canonicalize_fixture_source(
    value: str | bytes, network_probes: NetworkProbeListeners | None = None
) -> str | bytes:
    if network_probes is None:
        return value
    if isinstance(value, bytes):
        if b"__GOAL07_" in value:
            raise HarnessFailure("FIXTURE_PLACEHOLDER_UNEXPECTED")
        return (
            value.replace(
                f'const tcpPort = "{network_probes.tcp_port}";'.encode("ascii"),
                f'const tcpPort = "{TCP_PORT_TOKEN}";'.encode("ascii"),
            ).replace(
                f'const udpPort = "{network_probes.udp_port}";'.encode("ascii"),
                f'const udpPort = "{UDP_PORT_TOKEN}";'.encode("ascii"),
            )
        )
    if "__GOAL07_" in value:
        raise HarnessFailure("FIXTURE_PLACEHOLDER_UNEXPECTED")
    return (
        value.replace(
            f'const tcpPort = "{network_probes.tcp_port}";',
            f'const tcpPort = "{TCP_PORT_TOKEN}";',
        ).replace(
            f'const udpPort = "{network_probes.udp_port}";',
            f'const udpPort = "{UDP_PORT_TOKEN}";',
        )
    )


def fixture_text_fingerprint(
    value: str, network_probes: NetworkProbeListeners | None = None
) -> Fingerprint:
    canonical = canonicalize_fixture_source(value, network_probes)
    if not isinstance(canonical, str):
        raise TypeError("fixture text fingerprint must be text")
    return fingerprint_text(canonical)


def _accepted_fixture_source_template(edits: list[dict[str, Any]]) -> str:
    return apply_edits(EDITOR_SOURCE_BYTES, edits[:1]).decode("utf-8")


def clipboard_fingerprint(
    value: str, network_probes: NetworkProbeListeners
) -> Fingerprint:
    template = _accepted_fixture_source_template(
        provider_fixtures.fixture_edits(EDITOR_SOURCE_TEXT)
    )
    expected = template.replace(TCP_PORT_TOKEN, str(network_probes.tcp_port)).replace(
        UDP_PORT_TOKEN, str(network_probes.udp_port)
    )
    if value.encode("utf-8") != expected.encode("utf-8"):
        raise HarnessFailure("CLIPBOARD_BYTES_UNEXPECTED")
    return fixture_text_fingerprint(value, network_probes)


def fixture_fingerprint(path: Path, network_probes: NetworkProbeListeners) -> Fingerprint:
    raw = path.read_bytes()
    expected = fixture_source(network_probes).encode("utf-8")
    if raw != expected:
        raise HarnessFailure("FIXTURE_DISK_BYTES_UNEXPECTED")
    value = canonicalize_fixture_source(raw, network_probes)
    if not isinstance(value, bytes):
        raise TypeError("fixture fingerprint must be bytes")
    return fingerprint_bytes(value)
def apply_edits(source: bytes, edits: list[dict[str, Any]]) -> bytes:
    """Apply validated non-overlapping byte edits for expected-preview checks."""
    if not isinstance(source, bytes) or len(source) > MAX_EDIT_OUTPUT_BYTES:
        raise ValueError("invalid native fixture edit")
    if not isinstance(edits, list):
        raise ValueError("invalid native fixture edit")
    try:
        decoded_source = source.decode("utf-8")
    except UnicodeDecodeError:
        raise ValueError("invalid native fixture edit") from None
    utf8_boundaries = {0}
    offset = 0
    for character in decoded_source:
        offset += len(character.encode("utf-8"))
        utf8_boundaries.add(offset)
    for edit in edits:
        if (
            not isinstance(edit, dict)
            or set(edit) != {"range", "expected_source", "replacement"}
            or not isinstance(edit["range"], dict)
            or set(edit["range"]) != {"start", "end"}
            or not isinstance(edit["range"].get("start"), int)
            or isinstance(edit["range"].get("start"), bool)
            or not isinstance(edit["range"].get("end"), int)
            or isinstance(edit["range"].get("end"), bool)
            or not isinstance(edit.get("expected_source"), str)
            or not isinstance(edit.get("replacement"), str)
        ):
            raise ValueError("invalid native fixture edit")
    ordered = sorted(edits, key=lambda edit: edit["range"]["start"])
    output = bytearray()
    cursor = 0
    seen_offsets: set[int] = set()
    for edit in ordered:
        if (
            not isinstance(edit, dict)
            or set(edit) != {"range", "expected_source", "replacement"}
            or not isinstance(edit["range"], dict)
            or set(edit["range"]) != {"start", "end"}
            or not isinstance(edit["range"].get("start"), int)
            or isinstance(edit["range"].get("start"), bool)
            or not isinstance(edit["range"].get("end"), int)
            or isinstance(edit["range"].get("end"), bool)
            or not isinstance(edit.get("expected_source"), str)
            or not isinstance(edit.get("replacement"), str)
        ):
            raise ValueError("invalid native fixture edit")
        start = edit["range"]["start"]
        end = edit["range"]["end"]
        if (
            start < 0
            or end < start
            or end > len(source)
            or start not in utf8_boundaries
            or end not in utf8_boundaries
            or start in seen_offsets
            or start < cursor
        ):
            raise ValueError("invalid native fixture edit")
        seen_offsets.add(start)
        expected = edit["expected_source"].encode("utf-8")
        replacement = edit["replacement"].encode("utf-8")
        if len(replacement) > MAX_EDIT_OUTPUT_BYTES:
            raise ValueError("invalid native fixture edit")
        if source[start:end] != expected:
            raise ValueError("invalid native fixture edit")
        if source[start:end] == replacement:
            raise ValueError("invalid native fixture edit")
        output.extend(source[cursor:start])
        output.extend(replacement)
        if len(output) + len(source) - end > MAX_EDIT_OUTPUT_BYTES:
            raise ValueError("invalid native fixture edit")
        cursor = end
    maximum_subset_size = len(source)
    for edit in ordered:
        start = edit["range"]["start"]
        end = edit["range"]["end"]
        replacement_size = len(edit["replacement"].encode("utf-8"))
        removed_size = end - start
        if replacement_size > removed_size:
            maximum_subset_size += replacement_size - removed_size
            if maximum_subset_size > MAX_EDIT_OUTPUT_BYTES:
                raise ValueError("invalid native fixture edit")
    output.extend(source[cursor:])
    if len(output) > MAX_EDIT_OUTPUT_BYTES:
        raise ValueError("invalid native fixture edit")
    return bytes(output)


def expected_fingerprints() -> dict[str, dict[str, Any]]:
    edits = provider_fixtures.fixture_edits(EDITOR_SOURCE_TEXT)
    disk = fingerprint_bytes(SOURCE_BYTES)
    # Accept(h1) alone: Reject(h2) writes nothing and its Undo leaves h2 open,
    # so this is also the approved result Copy exports.
    one_accepted_source = _accepted_fixture_source_template(edits)
    one_accepted = fixture_text_fingerprint(one_accepted_source)
    expected = {
        "web_security_disk_before": disk,
        # The field shows the docked h1's replacement itself, not its line.
        "decisions_proposal_after": fingerprint_text(edits[0]["replacement"]),
        "decisions_editor_proposed": fingerprint_bytes(EDITOR_SOURCE_BYTES),
        "decisions_editor_one_accepted": one_accepted,
        "decisions_clipboard_copied": one_accepted,
        "decisions_editor_stale": fingerprint_text(STALE_EDIT),
        "decisions_disk_after": disk,
    }
    return {key: value.evidence() for key, value in expected.items()}


def expected_observations() -> dict[str, Any]:
    return {
        **expected_fingerprints(),
        "web_security_navigation_assigned_observed": True,
        "web_security_post_navigation_cell_results": [],
        "web_security_window_count": 1,
        "web_security_tcp_contact_count": 0,
        "web_security_udp_contact_count": 0,
    }


def _operation(expected_request_count: int) -> str:
    """The failure-code prefix of the request a consent hold sends."""
    return "REVIEW" if expected_request_count == 0 else "REVISION"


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


def validate_passed_case(case_id: str, observations: dict[str, Any]) -> None:
    if EXTRA_WINDOW_OBSERVATION_KEY in observations:
        raise ValueError("a passed case cannot carry extra windows")
    for key, expected in expected_observations().items():
        actual = (
            validate_fingerprint(observations[key])
            if key in FINGERPRINT_OBSERVATION_KEYS
            else observations[key]
        )
        if not _same_exact_value(actual, expected):
            kind = "bytes" if key in FINGERPRINT_OBSERVATION_KEYS else "value"
            raise ValueError(f"{key} does not hold the expected {kind}")
    if not fixture_cells_complete(observations["web_security_cell_results"]):
        raise ValueError("WebView pixel cells are incomplete")
    if observations["provider_request_count"] != EXPECTED_REQUEST_COUNT:
        raise ValueError("loopback provider did not receive one Review and one Revision")


CONTRACT = evidence.EvidenceContract(
    schema=SCHEMA,
    case_flows=CASE_FLOWS,
    observation_keys=OBSERVATION_KEYS | {EXTRA_WINDOW_OBSERVATION_KEY},
    fingerprint_keys=FINGERPRINT_OBSERVATION_KEYS,
    required_observations=REQUIRED_OBSERVATIONS,
    validate_runtime_scan=validate_runtime_scan,
    validate_passed_case=validate_passed_case,
    validate_case_observations=validate_extra_window_count,
    structured={
        "web_security_cell_results": validate_cell_results,
        "web_security_post_navigation_cell_results": validate_post_navigation_cell_results,
        EXTRA_WINDOW_OBSERVATION_KEY: validate_extra_windows,
    },
    private_sentinels=(
        DOCUMENT_SENTINEL,
        provider_fixtures.ANSWER_SENTINEL,
        provider_fixtures.RAW_RESPONSE_SENTINEL,
    ),
    safe_strings=SAFE_STRINGS,
    extra_keys=frozenset({"transport"}),
    validate_extra=validate_transport,
)


def new_evidence(expected_hash: str) -> dict[str, Any]:
    return evidence.new_evidence(
        CONTRACT,
        expected_hash,
        transport={
            "mode": "keyless_loopback",
            "provider": "openai-responses",
            "deterministic": True,
            "request_count": 0,
        },
    )


def validate_evidence(value: dict[str, Any]) -> None:
    evidence.validate_evidence(value, CONTRACT)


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


def review_settings_document(endpoint: str) -> bytes:
    return evidence.settings_document(
        {
            "show-welcome-on-startup": False,
            "model-provider": "openai-responses",
            "model-name": "goal07-loopback-model",
            "model-base-url": endpoint,
            "model-environment-key-identity": credential_target(
                endpoint, "openai-responses"
            ),
        }
    )


@functools.cache
def _expected_values() -> dict[str, Any]:
    return expected_observations()


def _same_exact_value(actual: Any, expected: Any) -> bool:
    return type(actual) is type(expected) and actual == expected


def record(observed: dict[str, Any], key: str, value: Any) -> None:
    recorded = value.evidence() if isinstance(value, Fingerprint) else value
    expected = _expected_values()[key]
    if not _same_exact_value(recorded, expected):
        phase_name = next((name for name in PHASES if key.startswith(f"{name}_")), None)
        suffix = key.removeprefix(f"{phase_name}_") if phase_name else key.partition("_")[2]
        raise HarnessFailure(f"{suffix.upper()}_UNEXPECTED")
    observed[key] = recorded


def record_network_contacts(
    observed: dict[str, Any], network_probes: NetworkProbeListeners
) -> None:
    counts = network_probes.snapshot()
    record(observed, "web_security_tcp_contact_count", counts["tcp_contacts"])
    record(observed, "web_security_udp_contact_count", counts["udp_contacts"])


class Goal07Harness(NativeHarness):
    def __init__(self, *args: Any) -> None:
        super().__init__(*args)
        self._credential = f"markturbo-goal07-{uuid.uuid4().hex}"

    def openai_api_key_for_child(self) -> str | None:
        return self._credential

    def profile(
        self, endpoint: str, network_probes: NetworkProbeListeners
    ) -> tuple[Path, Path, Path, Path, Path]:
        """The session's isolated roots, its one document and its settings."""
        data_root, config_root, workspace_root, stderr_path = self.case_roots(
            CASE_REVISION_SESSION
        )
        self.network_probes = network_probes
        self.source_text = fixture_source(network_probes)
        self.editor_source_text = self.source_text.replace("\r\n", "\n").replace("\r", "\n")
        write_durable(workspace_root / FIXTURE_FILE, self.source_text.encode("utf-8"))
        write_durable(config_root / "settings.toml", review_settings_document(endpoint))
        return data_root.parent, data_root, config_root, workspace_root, stderr_path

    def read_editor_fingerprint(self, app: Any) -> Fingerprint | None:
        editor = self.control_by_name(
            app.hwnd, EDITOR_NAME, "Edit", "SOURCE_EDITOR_UIA_CONTRACT_MISMATCH"
        )
        if editor is None or not editor.is_visible() or not editor.is_enabled():
            return None
        text = self.read_editor_text(app, editor)
        try:
            return fixture_text_fingerprint(text, self.network_probes)
        except TypeError:
            raise HarnessFailure("SOURCE_EDITOR_TEXT_INVALID") from None

    def _require_foreground(self, app: Any) -> None:
        self.win32.require_foreground(app.hwnd, self.ui_timeout)

    def _press(self, app: Any, automation_id: str, code: str) -> None:
        self._require_foreground(app)
        control = self.find_control(
            app, automation_id, "Button", f"{code}_UIA_TIMEOUT", f"{code}_UIA_CONTRACT_MISMATCH"
        )
        self.click_control(control, f"{code}_CLICK_FAILED")

    def _named_texts(self, app: Any, automation_id: str, name: str, code: str) -> str:
        """The line texts inside one exposed group named `name`, joined by newlines."""
        group = self.find_control(
            app, automation_id, "Group", f"{code}_UIA_TIMEOUT", f"{code}_UIA_CONTRACT_MISMATCH"
        )
        try:
            group_name = group.element_info.name
            names = [
                child.element_info.name
                for child in group.children()
                if child.element_info.control_type == "Text"
                and isinstance(child.element_info.name, str)
            ]
        except Exception as error:
            raise HarnessFailure(f"{code}_UIA_QUERY_FAILED", safe_exception_name(error)) from None
        if group_name != name:
            raise HarnessFailure(f"{code}_UIA_CONTRACT_MISMATCH")
        if not names:
            raise HarnessFailure(f"{code}_TEXT_UNAVAILABLE")
        return "\n".join(names)

    def _type_into(self, app: Any, automation_id: str, value: str, code: str) -> None:
        """Type `value` through the focused input, the same path a user takes."""
        field = self.find_control(
            app, automation_id, "Edit", f"{code}_UIA_TIMEOUT", f"{code}_UIA_CONTRACT_MISMATCH"
        )
        try:
            field.set_focus()
        except Exception as error:
            raise HarnessFailure(f"{code}_FOCUS_FAILED", safe_exception_name(error)) from None
        self.win32.send_unicode(app.hwnd, value)

        def typed() -> bool:
            control = self.control_by_id(
                app.hwnd, automation_id, "Edit", f"{code}_UIA_CONTRACT_MISMATCH"
            )
            return control is not None and control.iface_value.CurrentValue == value

        wait_until(typed, self.ui_timeout, f"{code}_INPUT_TIMEOUT", interval=0.025)

    def _open_consent_gate(
        self,
        provider: provider_fixtures.LoopbackRevisionServer,
        expected_request_count: int,
        open_gate: Any,
    ) -> None:
        snapshot = provider.request_snapshot()
        if (
            set(snapshot) != {"request_count", "invalid_request"}
            or snapshot["request_count"] != expected_request_count
            or snapshot["invalid_request"] is not False
        ):
            raise HarnessFailure(
                f"{_operation(expected_request_count)}_REQUEST_BEFORE_CONSENT_CLICK"
            )
        open_gate()

    def _wait_request_sent(
        self, provider: provider_fixtures.LoopbackRevisionServer, expected_request_count: int
    ) -> None:
        """Fail fast when the consent hold sent nothing: the request must reach
        the loopback within `REQUEST_SENT_TIMEOUT_SECONDS`. A request the
        loopback refused fails with the loopback's own code."""

        def sent() -> bool:
            snapshot = provider.request_snapshot()
            if snapshot["invalid_request"]:
                provider.verify_chain()
            return snapshot["request_count"] > expected_request_count

        wait_until(
            sent,
            REQUEST_SENT_TIMEOUT_SECONDS,
            f"{_operation(expected_request_count)}_REQUEST_NOT_SENT",
            interval=0.05,
        )

    def _approve_consent(
        self,
        app: Any,
        failure_code: str,
        *,
        provider: provider_fixtures.LoopbackRevisionServer,
        expected_request_count: int | None = None,
        open_gate: Any = None,
    ) -> None:
        send = self.find_control(
            app,
            CONSENT_SEND_AUTOMATION_ID,
            "Button",
            "CONSENT_SEND_UIA_TIMEOUT",
            "CONSENT_SEND_UIA_CONTRACT_MISMATCH",
        )
        if expected_request_count is None or open_gate is None:
            raise HarnessFailure("CONSENT_GATE_CONFIGURATION_INVALID")
        self._open_consent_gate(provider, expected_request_count, open_gate)

        def card_open() -> bool:
            return self.control_by_id(
                app.hwnd,
                CONSENT_SEND_AUTOMATION_ID,
                "Button",
                "CONSENT_SEND_UIA_CONTRACT_MISMATCH",
            ) is not None

        def hold() -> None:
            self.hold_consent_until_sent(
                app,
                send,
                CONSENT_HOLD_SECONDS,
                failure_code,
                await_sent=lambda: self._wait_request_sent(
                    provider, expected_request_count
                ),
                card_open=card_open,
                not_sent_code=f"{_operation(expected_request_count)}_REQUEST_NOT_SENT",
            )

        provider.dispatch_consent_click(expected_request_count, hold)

    def run_review(self, app: Any, provider: provider_fixtures.LoopbackRevisionServer) -> None:
        """Ctrl+Enter reaches the editor the Web pane handed the keyboard back
        to, never after a refocus."""
        if self.win32.foreground_focus(app.hwnd) != app.hwnd:
            raise HarnessFailure("WEB_TO_SOURCE_NATIVE_FOCUS_LOST")
        # The keyboard just came back to the editor: its key bindings and the
        # app's Ctrl+Enter reach the window's keymap with a later frame.
        self.win32.wait_frames()
        self.win32.send_shortcut(app.hwnd, VK_RETURN)
        self._approve_consent(
            app,
            "REVIEW_CONSENT_HOLD_FAILED",
            provider=provider,
            expected_request_count=0,
            open_gate=provider.grant_review_consent,
        )
        self.wait_name(
            app,
            REVIEW_RESULT_MARKER,
            "Text",
            "REVIEW_RESULT_UIA_TIMEOUT",
            max(self.ui_timeout, ANSWER_TIMEOUT_SECONDS),
        )

    def _set_answer(self, app: Any, value: str) -> None:
        self._type_into(app, REVIEW_ANSWER_INPUT_AUTOMATION_ID, value, "REVIEW_ANSWER")
        self._press(app, REVIEW_ANSWER_AUTOMATION_ID, "REVIEW_ANSWER_SUBMIT")

    def request_revision(
        self,
        app: Any,
        *,
        provider: provider_fixtures.LoopbackRevisionServer,
        hunks: int,
    ) -> None:
        self._set_answer(app, provider_fixtures.ANSWER_TEXT)
        self._press(app, PREPARE_REVISION_AUTOMATION_ID, "REVISION_PREPARE")
        self._approve_consent(
            app,
            "REVISION_CONSENT_HOLD_FAILED",
            provider=provider,
            expected_request_count=1,
            open_gate=provider.grant_revision_consent,
        )
        self.wait_name(
            app,
            f"0 of {hunks} decided",
            "Text",
            "REVISION_PROPOSAL_UIA_TIMEOUT",
            max(self.ui_timeout, ANSWER_TIMEOUT_SECONDS),
        )

    def review_and_revise(
        self, app: Any, provider: provider_fixtures.LoopbackRevisionServer
    ) -> int:
        """The session's Review -> answer -> Revision chain; its hunk count."""
        source_text = self.editor_source_text
        provider.begin_chain(source_text)
        hunks = len(provider_fixtures.fixture_edits(source_text))
        self.run_review(app, provider)
        self.request_revision(app, provider=provider, hunks=hunks)
        return hunks

    def _wait_decided(self, app: Any, decided: int, total: int, code: str) -> None:
        self.wait_name(app, f"{decided} of {total} decided", "Text", code)

    def _wait_next_hunk(self, app: Any) -> None:
        wait_until(
            lambda: not any(
                self.name_present(app, word, "Text") for word in REVISION_DECISION_WORDS
            ),
            self.ui_timeout,
            "REVISION_NEXT_HUNK_TIMEOUT",
            interval=0.05,
        )

    def decide_hunks(
        self, app: Any, decisions: list[bool], total: int, decided: int = 0
    ) -> None:
        """Press Accept/Reject on the docked hunk, in order, from `decided` of `total`.

        Each decision is waited for by its count. While hunks remain undecided
        the field keeps the decided one docked (showing `Accepted`/`Rejected`)
        until it brings the next undecided one forward, so the next press waits
        for that word to go: a press in between would decide the same hunk
        again.
        """
        for accepted in decisions:
            automation_id = (
                REVISION_ACCEPT_AUTOMATION_ID if accepted else REVISION_REJECT_AUTOMATION_ID
            )
            self._press(app, automation_id, "REVISION_ACCEPT" if accepted else "REVISION_REJECT")
            decided += 1
            self._wait_decided(app, decided, total, "REVISION_DECISION_TIMEOUT")
            if decided < total:
                self._wait_next_hunk(app)

    def undo_decision(self, app: Any, decided_after: int, total: int) -> None:
        """`Undo` takes the last decision back with its text."""
        self._press(app, REVISION_UNDO_AUTOMATION_ID, "REVISION_UNDO")
        self._wait_decided(app, decided_after, total, "REVISION_UNDO_TIMEOUT")

    def done(self, app: Any, outcome: str) -> None:
        self._press(app, REVISION_DONE_AUTOMATION_ID, "REVISION_DONE")
        self.wait_name(app, outcome, "Text", "REVISION_DONE_OUTCOME_TIMEOUT")

    def copy_approved(self, app: Any) -> str:
        """`Copy`'s text through the real OS clipboard; the session restores the
        user's text when the run ends."""
        # Clear the clipboard first so an unchanged old value cannot
        # accidentally satisfy the copy assertion.
        self.write_text_clipboard(None)
        copy = self.find_control(
            app,
            REVISION_COPY_AUTOMATION_ID,
            "Button",
            "REVISION_COPY_UIA_TIMEOUT",
            "REVISION_COPY_UIA_CONTRACT_MISMATCH",
        )
        self.click_control(copy, "REVISION_COPY_CLICK_FAILED")
        return self.wait_clipboard_text("REVISION_COPY_CLIPBOARD_TIMEOUT")

    def read_fixture_cell_results(self, app: Any) -> list[bool]:
        from .visual import AppWindow, VisualFailure, capture_window

        try:
            rectangle = AppWindow(self.win32, app.window).webview_rect(self.ui_timeout)
            image = capture_window(app.hwnd)
        except VisualFailure as error:
            raise HarnessFailure(error.code, error.detail) from None
        left, top, right, bottom = rectangle
        if (
            left < 0
            or top < 0
            or right > image.width
            or bottom > image.height
            or right <= left
            or bottom <= top
        ):
            raise HarnessFailure("WEBVIEW_PIXEL_REGION_INVALID")
        return detect_fixture_cells(image.crop(rectangle))

    def phase_web_security(
        self, app: Any, _provider: provider_fixtures.LoopbackRevisionServer, source: Path
    ) -> dict[str, Any]:
        observed: dict[str, Any] = {}
        network_probes = self.network_probes
        record(observed, "web_security_disk_before", fixture_fingerprint(source, network_probes))
        self.set_compatibility(app, True)
        self.view_command(app, "Preview")

        about_to_navigate_index = len(FIXTURE_ATTEMPT_SOURCE) + 1
        assigned_index = len(FIXTURE_ATTEMPT_SOURCE) + 2
        about_to_navigate_seen = False
        navigation_assigned_seen = False

        def completed_cells() -> list[bool] | None:
            nonlocal about_to_navigate_seen, navigation_assigned_seen
            cells = self.read_fixture_cell_results(app)
            if len(cells) > about_to_navigate_index and cells[about_to_navigate_index] is True:
                about_to_navigate_seen = True
            if len(cells) > assigned_index and cells[assigned_index] is True:
                navigation_assigned_seen = True
            return cells if fixture_cells_complete(cells) else None

        try:
            cell_results = wait_until(
                completed_cells,
                self.ui_timeout,
                "PIXEL_CELLS_TIMEOUT",
                interval=0.1,
            )
        except HarnessFailure as error:
            if error.code == "PIXEL_CELLS_TIMEOUT" and not about_to_navigate_seen:
                raise HarnessFailure("SELF_NAVIGATION_PREPARE_NOT_VISIBLE") from error
            raise
        observed["web_security_cell_results"] = cell_results
        if app.process.poll() is not None:
            raise HarnessFailure("APP_EXITED_AFTER_DOCUMENT_SCRIPT")

        if not navigation_assigned_seen:
            def assignment_visible() -> bool:
                cells = self.read_fixture_cell_results(app)
                return len(cells) > assigned_index and cells[assigned_index] is True

            navigation_assigned_seen = wait_until(
                assignment_visible,
                SELF_NAVIGATION_ASSIGNED_TIMEOUT_SECONDS,
                "SELF_NAVIGATION_ASSIGNED_NOT_OBSERVED",
                interval=SELF_NAVIGATION_SAMPLE_INTERVAL_SECONDS,
            )

        post_navigation_cells: list[bool] | None = None
        fixture_absent_since: float | None = None

        def frame_replaced() -> bool | None:
            nonlocal fixture_absent_since, post_navigation_cells
            try:
                cells = self.read_fixture_cell_results(app)
            except Exception:
                fixture_absent_since = None
                raise
            if cells:
                fixture_absent_since = None
                return None
            now = time.monotonic()
            if fixture_absent_since is None:
                fixture_absent_since = now
                return None
            if now - fixture_absent_since < SELF_NAVIGATION_EMPTY_FRAME_STABILITY_SECONDS:
                return None
            post_navigation_cells = cells
            return True

        wait_until(
            frame_replaced,
            SELF_NAVIGATION_FRAME_TIMEOUT_SECONDS,
            "SELF_NAVIGATION_FRAME_NOT_REPLACED",
            interval=SELF_NAVIGATION_SAMPLE_INTERVAL_SECONDS,
        )
        if post_navigation_cells is None:
            raise HarnessFailure("SELF_NAVIGATION_SAMPLE_TWO_NOT_OBSERVED")
        observed["web_security_navigation_assigned_observed"] = navigation_assigned_seen
        self.win32.sleep(NETWORK_PROBE_SETTLE_SECONDS)
        post_navigation_cells = self.read_fixture_cell_results(app)
        if post_navigation_cells:
            raise HarnessFailure("SELF_NAVIGATION_FRAME_NOT_REPLACED")
        record(
            observed,
            "web_security_post_navigation_cell_results",
            post_navigation_cells,
        )
        record_network_contacts(observed, network_probes)
        windows = self.win32.visible_top_level_windows(app.process.active_process_ids())
        if windows != (app.hwnd,):
            # The next run sees what the extra window is, without leaking a
            # title that could name a document.
            extras = [
                self.win32.window_facts(hwnd, app.hwnd) for hwnd in windows if hwnd != app.hwnd
            ]
            raise HarnessFailure(
                "APP_WINDOW_COUNT_UNEXPECTED",
                observations={EXTRA_WINDOW_OBSERVATION_KEY: extras},
            )
        if self.win32.foreground_window() != app.hwnd:
            raise HarnessFailure("APP_WINDOW_FOREGROUND_LOST")
        record(observed, "web_security_window_count", len(windows))
        # Leaving the Web pane hands keyboard ownership back to the main
        # window without a refocus. Prove that before the renderer switch,
        # which also sends focus back to the editor.
        self.view_command(app, "Edit")
        self.editor_control(app)
        wait_until(
            lambda: self.win32.foreground_focus(app.hwnd) == app.hwnd,
            self.ui_timeout,
            "WEB_TO_SOURCE_NATIVE_FOCUS_TIMEOUT",
        )
        self.set_compatibility(app, False)
        return observed

    def phase_decisions(
        self, app: Any, provider: provider_fixtures.LoopbackRevisionServer, source: Path
    ) -> dict[str, Any]:
        total = self.review_and_revise(app, provider)
        observed: dict[str, Any] = {}
        record(
            observed,
            "decisions_proposal_after",
            fingerprint_text(
                self._named_texts(
                    app,
                    REVISION_PROPOSAL_AFTER_AUTOMATION_ID,
                    REVISION_PROPOSAL_AFTER_NAME,
                    "REVISION_PROPOSAL_AFTER",
                )
            ),
        )
        record(observed, "decisions_editor_proposed", self.editor_fingerprint(app))
        # Accept(h1) writes the executable hunk at once, across the CJK/emoji
        # line's offsets.
        self.decide_hunks(app, [True], total)
        record(observed, "decisions_editor_one_accepted", self.editor_fingerprint(app))
        # Reject(h2) decides the last hunk; Undo takes only the rejection back.
        self.decide_hunks(app, [False], total, decided=1)
        self.undo_decision(app, 1, total)
        record(
            observed,
            "decisions_clipboard_copied",
            clipboard_fingerprint(self.copy_approved(app), self.network_probes),
        )
        # An edit over the whole document touches the open h2's part: the
        # field says so and offers no Accept.
        record(observed, "decisions_editor_stale", self.replace_editor(app, STALE_EDIT))
        self.wait_name(
            app, REVISION_PART_CHANGED_TEXT, "Text", "REVISION_PART_CHANGED_UIA_TIMEOUT"
        )
        if not self.control_absent(
            app,
            REVISION_ACCEPT_AUTOMATION_ID,
            "Button",
            "REVISION_ACCEPT_UIA_QUERY_FAILED",
            "REVISION_ACCEPT_UIA_CONTRACT_MISMATCH",
        ):
            raise HarnessFailure("REVISION_OFFERS_ACCEPT")
        self.done(app, REVISION_APPLIED)
        record(observed, "decisions_disk_after", fixture_fingerprint(source, self.network_probes))
        provider.verify_chain()
        return observed

    def _finalize_observations(
        self,
        provider: provider_fixtures.LoopbackRevisionServer,
        case_root: Path,
        app: Any,
        observations: dict[str, Any],
    ) -> dict[str, Any]:
        """Reap the app before the provider's last check and the privacy scan."""
        self.reap(app)
        self.network_probes.close()
        record_network_contacts({}, self.network_probes)
        provider.verify_chain()
        observations["provider_request_count"] = provider.request_count
        observations["runtime_scan"] = scan_case_artifacts(case_root, self._credential)
        return observations

    def scenario_revision_session(self) -> dict[str, Any]:
        with NetworkProbeListeners() as network_probes:
            provider = provider_fixtures.LoopbackRevisionServer().start()
            app = None
            try:
                case_root, data, config, workspace, stderr = self.profile(
                    provider.base_url, network_probes
                )
                source = workspace / FIXTURE_FILE
                app = self.launch_app(source, data, config, workspace, stderr)
                observations: dict[str, Any] = {
                    "flow": CASE_FLOWS[CASE_REVISION_SESSION],
                    "process_context": app.security_context.evidence(),
                }
                phases = (self.phase_web_security, self.phase_decisions)
                for run, name_of_phase in zip(phases, PHASES, strict=True):
                    with phase(name_of_phase.upper()):
                        observations.update(run(app, provider, source))
                with phase("QUIT"):
                    self.quit_via_menu(app)
                    self.click_quit_decision(app, "Discard")
                    self.wait_process_exit(app)
                return self._finalize_observations(provider, case_root, app, observations)
            finally:
                try:
                    if app is not None and app.process.poll() is None:
                        self.reap(app)
                finally:
                    provider.close()

    def scenario(self, case_id: str) -> dict[str, Any]:
        observations = {CASE_REVISION_SESSION: self.scenario_revision_session}[case_id]()
        try:
            evidence.validate_case(
                CONTRACT, case_id, observations, self.parent_context.evidence()
            )
        except (KeyError, TypeError, ValueError) as error:
            raise HarnessFailure("CASE_CONTRACT_FAILED", safe_exception_name(error)) from None
        return observations


def native_run_plan() -> NativeRunPlan:
    return NativeRunPlan(
        required_case_ids=REQUIRED_CASE_IDS,
        workdir_prefix="markturbo-goal-07-native-",
        new_evidence=new_evidence,
        validate_evidence=validate_evidence,
        finalize_evidence=finalize_evidence,
        preflight=preflight,
        ui_types_loader=load_pywinauto,
        harness_factory=Goal07Harness,
        scenarios=lambda harness: tuple(
            lambda case_id=case_id: harness.scenario(case_id)
            for case_id in REQUIRED_CASE_IDS
        ),
    )


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = evidence.build_parser(__doc__.splitlines()[0], "goal-07", REQUIRED_CASE_IDS)
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    return main_native_acceptance(args, native_run_plan())


if __name__ == "__main__":
    raise SystemExit(main())
