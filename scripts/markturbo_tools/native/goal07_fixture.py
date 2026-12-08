"""Synthetic Goal 07 document, sandbox observations, and expected byte fingerprints."""

from __future__ import annotations

import socket
from pathlib import Path
from typing import Any

from .runtime import Fingerprint, HarnessFailure, fingerprint_bytes, fingerprint_text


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


def fixture_fingerprint(path: Path, network_probes: NetworkProbeListeners) -> Fingerprint:
    raw = path.read_bytes()
    expected = fixture_source(network_probes).encode("utf-8")
    if raw != expected:
        raise HarnessFailure("FIXTURE_DISK_BYTES_UNEXPECTED")
    value = canonicalize_fixture_source(raw, network_probes)
    if not isinstance(value, bytes):
        raise TypeError("fixture fingerprint must be bytes")
    return fingerprint_bytes(value)


