"""Window capture, CDP WebView compositing, and window inspection helpers."""

from __future__ import annotations

import base64
import ctypes
import ctypes.wintypes as wt
import io
import json
import os
import socket
import struct
import sys
import time
import urllib.parse
import urllib.request
from typing import Any

from ...win32_core import (
    POINT,
    RECT,
    declare_user32_window_core,
    load_dll,
)
from ..runtime import wait_until
from ..selectors import WEB_VIEW_AUTOMATION_ID
from ..win32 import Win32
from .matrix import (
    ACTIONABLE_ROLES,
    UI_TIMEOUT,
    VisualFailure,
    color_distance,
)


def _visual_debug() -> bool:
    visual = sys.modules.get(__package__ or "")
    return bool(getattr(visual, "DEBUG", False))


class CdpError(RuntimeError):
    pass


class WebSocket:
    """The RFC 6455 subset CDP needs, so capture adds no dependency."""

    def __init__(self, url: str, timeout: float = 10.0) -> None:
        parsed = urllib.parse.urlparse(url)
        if parsed.scheme != "ws" or not parsed.hostname or not parsed.port:
            raise CdpError("unsupported websocket URL")
        self.socket = socket.create_connection((parsed.hostname, parsed.port), timeout=timeout)
        self.socket.settimeout(timeout)
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        path = parsed.path or "/"
        request = (
            f"GET {path} HTTP/1.1\r\n"
            f"Host: {parsed.hostname}:{parsed.port}\r\n"
            "Upgrade: websocket\r\n"
            "Connection: Upgrade\r\n"
            f"Sec-WebSocket-Key: {key}\r\n"
            "Sec-WebSocket-Version: 13\r\n"
            "Origin: http://127.0.0.1\r\n\r\n"
        )
        self.socket.sendall(request.encode("ascii"))
        response = b""
        while b"\r\n\r\n" not in response:
            chunk = self.socket.recv(4096)
            if not chunk:
                raise CdpError("websocket handshake closed")
            response += chunk
        if b" 101 " not in response.split(b"\r\n", 1)[0]:
            raise CdpError("websocket handshake refused")

    def send(self, payload: dict[str, Any]) -> None:
        data = json.dumps(payload, separators=(",", ":")).encode("utf-8")
        header = bytearray([0x81])
        masked = 0x80
        if len(data) < 126:
            header.append(masked | len(data))
        elif len(data) < 65536:
            header.append(masked | 126)
            header.extend(struct.pack("!H", len(data)))
        else:
            header.append(masked | 127)
            header.extend(struct.pack("!Q", len(data)))
        mask = os.urandom(4)
        header.extend(mask)
        masked_data = bytes(byte ^ mask[index % 4] for index, byte in enumerate(data))
        self.socket.sendall(bytes(header) + masked_data)

    def receive(self) -> dict[str, Any]:
        first = self.socket.recv(2)
        if len(first) < 2:
            raise CdpError("websocket closed")
        opcode = first[0] & 0x0F
        length = first[1] & 0x7F
        if length == 126:
            length = struct.unpack("!H", self.socket.recv(2))[0]
        elif length == 127:
            length = struct.unpack("!Q", self.socket.recv(8))[0]
        mask = self.socket.recv(4) if first[1] & 0x80 else None
        payload = b""
        while len(payload) < length:
            chunk = self.socket.recv(length - len(payload))
            if not chunk:
                raise CdpError("websocket closed")
            payload += chunk
        if mask:
            payload = bytes(byte ^ mask[index % 4] for index, byte in enumerate(payload))
        if opcode == 0x9:
            self.send({"type": "pong"})
            return self.receive()
        if opcode == 0x8:
            raise CdpError("websocket closed")
        if opcode != 0x1:
            return self.receive()
        return json.loads(payload.decode("utf-8"))

    def call(
        self, identifier: int, method: str, params: dict[str, Any] | None = None
    ) -> dict[str, Any]:
        self.send({"id": identifier, "method": method, "params": params or {}})
        while True:
            message = self.receive()
            if message.get("id") == identifier:
                if "error" in message:
                    raise CdpError("CDP command failed")
                return message.get("result", {})

    def close(self) -> None:
        try:
            self.socket.close()
        except OSError:
            pass


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return int(probe.getsockname()[1])


def cdp_page_target(port: int, timeout: float = UI_TIMEOUT) -> str:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(
                f"http://127.0.0.1:{port}/json/list", timeout=2
            ) as response:
                targets = json.loads(response.read().decode("utf-8"))
            pages = [target for target in targets if target.get("type") == "page"]
            if pages:
                return str(pages[0]["webSocketDebuggerUrl"])
        except (OSError, ValueError, KeyError):
            pass
        time.sleep(0.25)
    raise VisualFailure("WEBVIEW_CDP_TARGET_MISSING")


def cdp_page_png(port: int) -> bytes:
    websocket = WebSocket(cdp_page_target(port))
    try:
        websocket.call(1, "Page.enable")
        result = websocket.call(
            2,
            "Page.captureScreenshot",
            {"format": "png", "fromSurface": True, "captureBeyondViewport": False},
        )
        encoded = result.get("data")
        if not isinstance(encoded, str):
            raise CdpError("CDP screenshot has no data")
        return base64.b64decode(encoded)
    finally:
        websocket.close()


def dpi_awareness() -> tuple[int, int, tuple[int, int, int, int]]:
    user32 = load_dll("user32")
    declare_user32_window_core(user32)
    try:
        user32.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
    except (AttributeError, OSError):
        user32.SetProcessDPIAware()
    width = int(user32.GetSystemMetrics(0))
    height = int(user32.GetSystemMetrics(1))
    rect = RECT()
    if not user32.SystemParametersInfoW(0x0030, 0, ctypes.byref(rect), 0):
        rect = RECT(0, 0, width, height)
    return width, height, (rect.left, rect.top, rect.right, rect.bottom)


class _BitmapInfoHeader(ctypes.Structure):
    _fields_ = [
        ("biSize", wt.DWORD),
        ("biWidth", ctypes.c_long),
        ("biHeight", ctypes.c_long),
        ("biPlanes", wt.WORD),
        ("biBitCount", wt.WORD),
        ("biCompression", wt.DWORD),
        ("biSizeImage", wt.DWORD),
        ("biXPelsPerMeter", ctypes.c_long),
        ("biYPelsPerMeter", ctypes.c_long),
        ("biClrUsed", wt.DWORD),
        ("biClrImportant", wt.DWORD),
    ]


class _BitmapInfo(ctypes.Structure):
    _fields_ = [("bmiHeader", _BitmapInfoHeader), ("bmiColors", wt.DWORD * 3)]


def capture_window(hwnd: int) -> Any:
    """The window's client area through PrintWindow, without screen focus."""
    from PIL import Image

    user32 = load_dll("user32")
    declare_user32_window_core(user32)
    gdi32 = load_dll("gdi32")
    rect = RECT()
    if not user32.GetClientRect(hwnd, ctypes.byref(rect)):
        raise VisualFailure("CAPTURE_CLIENT_RECT_FAILED")
    width, height = rect.right, rect.bottom
    if width <= 0 or height <= 0:
        raise VisualFailure("CAPTURE_EMPTY_WINDOW")
    screen = gdi32.CreateCompatibleDC(None)
    dc = gdi32.CreateCompatibleDC(screen)
    bitmap = None
    try:
        info = _BitmapInfo()
        info.bmiHeader.biSize = ctypes.sizeof(_BitmapInfoHeader)
        info.bmiHeader.biWidth = width
        info.bmiHeader.biHeight = -height
        info.bmiHeader.biPlanes = 1
        info.bmiHeader.biBitCount = 32
        info.bmiHeader.biCompression = 0
        bits = ctypes.c_void_p()
        bitmap = gdi32.CreateDIBSection(
            dc, ctypes.byref(info), 0, ctypes.byref(bits), None, 0
        )
        if not bitmap or not bits:
            raise VisualFailure("CAPTURE_BITMAP_FAILED")
        old = gdi32.SelectObject(dc, bitmap)
        try:
            if not user32.PrintWindow(hwnd, dc, 3):
                raise VisualFailure("CAPTURE_PRINTWINDOW_FAILED")
            raw = ctypes.string_at(bits, width * height * 4)
        finally:
            gdi32.SelectObject(dc, old)
        return Image.frombuffer("RGBA", (width, height), raw, "raw", "BGRA", 0, 1).convert("RGB")
    finally:
        if bitmap:
            gdi32.DeleteObject(bitmap)
        gdi32.DeleteDC(dc)
        gdi32.DeleteDC(screen)


def area(rect: tuple[int, int, int, int]) -> int:
    return (rect[2] - rect[0]) * (rect[3] - rect[1])


def composite_web(image: Any, page_png: bytes, rect: tuple[int, int, int, int]) -> Any:
    from PIL import Image

    page = Image.open(io.BytesIO(page_png)).convert("RGB")
    left = max(0, rect[0])
    top = max(0, rect[1])
    right = min(image.width, rect[2])
    bottom = min(image.height, rect[3])
    if right <= left or bottom <= top:
        raise VisualFailure("WEBVIEW_RECT_OUTSIDE_WINDOW")
    page = page.resize((right - left, bottom - top), Image.LANCZOS)
    composed = image.copy()
    composed.paste(page, (left, top))
    return composed


def web_content_present(image: Any, rect: tuple[int, int, int, int]) -> bool:
    """Whether the compatibility pane has more than its empty page ground."""
    left = max(0, rect[0])
    top = max(0, rect[1])
    right = min(image.width, rect[2])
    bottom = min(image.height, rect[3])
    if right <= left or bottom <= top:
        return False
    ground = image.getpixel((left, top))
    changed = 0
    total = 0
    for y in range(top, bottom, 4):
        for x in range(left, right, 4):
            total += 1
            if color_distance(image.getpixel((x, y)), ground) > 24:
                changed += 1
    return changed >= max(64, total // 1000)


class AppWindow:
    """The window geometry, accessibility and obstruction checks of a cell."""

    def __init__(self, win32: Win32, win: Any) -> None:
        self.win32 = win32
        self.win = win
        self.hwnd = int(win.handle)

    def resize_client(self, width: int, height: int, work: tuple[int, int, int, int]) -> None:
        user32 = self.win32.user32
        for _ in range(3):
            outer = RECT()
            client = RECT()
            if not user32.GetWindowRect(self.hwnd, ctypes.byref(outer)):
                raise VisualFailure("WINDOW_RECT_MISSING")
            if not user32.GetClientRect(self.hwnd, ctypes.byref(client)):
                raise VisualFailure("CLIENT_RECT_MISSING")
            outer_width = (outer.right - outer.left) + (width - client.right)
            outer_height = (outer.bottom - outer.top) + (height - client.bottom)
            x = max(0, work[0] + (work[2] - work[0] - outer_width) // 2)
            y = max(0, work[1] + (work[3] - work[1] - outer_height) // 2)
            placed = bool(
                user32.SetWindowPos(
                    self.hwnd,
                    0,
                    x,
                    y,
                    outer_width,
                    outer_height,
                    0x0004 | 0x0010 | 0x0400,
                )
            )
            if not placed:
                raise VisualFailure("WINDOW_RESIZE_FAILED")
            time.sleep(0.35)
            user32.GetClientRect(self.hwnd, ctypes.byref(client))
            if _visual_debug():
                print(
                    f"  resize {width}x{height}: placed={placed} "
                    f"client={client.right}x{client.bottom}",
                    file=sys.stderr,
                    flush=True,
                )
            if client.right == width and client.bottom == height:
                return
        raise VisualFailure("WINDOW_VIEWPORT_MISMATCH")

    def foreground(self) -> bool:
        return int(self.win32.user32.GetForegroundWindow() or 0) == self.hwnd

    def accessibility(self) -> dict[str, Any]:
        """Names and roles of the actionable controls in the current state."""
        roles: dict[str, int] = {}
        unnamed: list[dict[str, Any]] = []
        document_checkboxes = 0
        for control in self.win.descendants():
            try:
                info = control.element_info
                role = (info.control_type or "").strip()
                if role not in ACTIONABLE_ROLES:
                    continue
                name = (info.name or "").strip()
                automation_id = (info.automation_id or "").strip()
                rectangle = control.rectangle()
                focusable = control.is_keyboard_focusable()
                enabled = control.is_enabled()
            except Exception:  # noqa: BLE001 - UIA element can go stale
                continue
            if role == "Button" and rectangle.bottom - rectangle.top > 200:
                continue
            if role == "CheckBox" and not name:
                document_checkboxes += 1
                continue
            roles[role] = roles.get(role, 0) + 1
            if not name:
                unnamed.append(
                    {
                        "role": role,
                        "automation_id": automation_id,
                        "focusable": focusable,
                        "enabled": enabled,
                        "bounds": [
                            rectangle.left,
                            rectangle.top,
                            rectangle.right,
                            rectangle.bottom,
                        ],
                    }
                )
        return {
            "roles": dict(sorted(roles.items())),
            "control_count": sum(roles.values()),
            "document_checkboxes": document_checkboxes,
            "unnamed": unnamed,
        }

    def webview_rect(self, timeout: float = UI_TIMEOUT) -> tuple[int, int, int, int]:
        """The compatibility WebView's client rectangle."""

        def locate() -> tuple[int, int, int, int] | None:
            left, top, _right, _bottom = self.client_rect()
            best: tuple[int, int, int, int] | None = None
            for control in self.win.descendants():
                try:
                    if control.element_info.automation_id != WEB_VIEW_AUTOMATION_ID:
                        continue
                    rectangle = control.rectangle()
                except Exception:  # noqa: BLE001 - UIA element can go stale
                    continue
                candidate = (
                    rectangle.left - left,
                    rectangle.top - top,
                    rectangle.right - left,
                    rectangle.bottom - top,
                )
                if candidate[2] <= candidate[0] or candidate[3] <= candidate[1]:
                    continue
                if best is None or area(candidate) > area(best):
                    best = candidate
            return best

        return wait_until(locate, timeout, "WEBVIEW_RECT_MISSING", interval=0.25)

    def client_rect(self) -> tuple[int, int, int, int]:
        client = RECT()
        if not self.win32.user32.GetClientRect(self.hwnd, ctypes.byref(client)):
            raise VisualFailure("CLIENT_RECT_MISSING")
        origin = POINT(0, 0)
        if not self.win32.user32.ClientToScreen(self.hwnd, ctypes.byref(origin)):
            raise VisualFailure("CLIENT_ORIGIN_MISSING")
        return origin.x, origin.y, origin.x + client.right, origin.y + client.bottom

    def window_size(self) -> tuple[int, int]:
        outer = RECT()
        if not self.win32.user32.GetWindowRect(self.hwnd, ctypes.byref(outer)):
            raise VisualFailure("WINDOW_RECT_MISSING")
        return outer.right - outer.left, outer.bottom - outer.top

    def park_pointer(self) -> None:
        """Move the pointer off every control so no hover reaches a capture."""
        user32 = self.win32.user32
        x = int(user32.GetSystemMetrics(0)) - 1
        y = int(user32.GetSystemMetrics(1)) - 1
        left, top, right, bottom = self.client_rect()
        if left <= x < right and top <= y < bottom:
            x, y = right - 2, bottom - 2
        user32.SetCursorPos(x, y)

    def make_topmost(self) -> bool:
        user32 = self.win32.user32
        placed = bool(
            user32.SetWindowPos(self.hwnd, -1, 0, 0, 0, 0, 0x0001 | 0x0002 | 0x0010)
        )
        try:
            dwmapi = load_dll("dwmapi")
            dwmapi.DwmFlush()
        except (AttributeError, OSError):
            pass
        return placed

    def obstruction(self) -> dict[str, Any]:
        left, top, right, bottom = self.client_rect()
        user32 = self.win32.user32
        foreground = int(user32.GetForegroundWindow() or 0)
        points = {
            "center": ((left + right) // 2, (top + bottom) // 2),
            "top_left": (left + 8, top + 8),
            "top_right": (right - 8, top + 8),
            "bottom_left": (left + 8, bottom - 8),
            "bottom_right": (right - 8, bottom - 8),
        }
        hits: dict[str, bool] = {}
        for name, (x, y) in points.items():
            hit = int(user32.WindowFromPoint(POINT(x, y)) or 0)
            hits[name] = bool(hit) and (
                hit == self.hwnd or bool(user32.IsChild(self.hwnd, hit))
            )
        return {
            "foreground_window_matches": foreground == self.hwnd,
            "point_hits_app": hits,
            "visible": bool(user32.IsWindowVisible(self.hwnd)),
        }
