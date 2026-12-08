"""Visual UIA harness, profile lifecycle, companion font seeding, and cell runner."""

from __future__ import annotations

import contextlib
import ctypes
import ctypes.wintypes as wt
import hashlib
import json
import os
import subprocess
import sys
import time
import uuid
from collections.abc import Callable, Iterator
from dataclasses import asdict
from pathlib import Path
from typing import Any

from ..app import NativeHarness, RunningApp
from ..runtime import (
    HarnessBlocked,
    HarnessFailure,
    phase,
    safe_exception_name,
    safe_failure_type,
    sha256_file,
)
from ..selectors import (
    CJK_OPTICS_AUTOMATION_ID,
    CJK_OPTICS_VARIANTS,
    CONSENT_HOLD_SECONDS,
    CONSENT_SEND_AUTOMATION_ID,
    CONFLICT_KEEP_MINE_AUTOMATION_ID,
    CONTEXT_CLOSE_AUTOMATION_ID,
    MENU_CONTEXT_AUTOMATION_ID,
    MENU_SAVE_AUTOMATION_ID,
    MENU_SETTINGS_AUTOMATION_ID,
    MENU_WEB_AUTOMATION_ID,
    REVIEW_AGAIN_AUTOMATION_ID,
    REVIEW_ANSWER_INPUT_AUTOMATION_ID,
    REVIEW_CANCEL_AUTOMATION_ID,
    SETTINGS_CLOSE_AUTOMATION_ID,
    TITLE_FILE_AUTOMATION_ID,
    TITLE_REVIEW_AUTOMATION_ID,
    VIEW_BUTTON_AUTOMATION_ID,
    WEB_VIEW_AUTOMATION_ID,
    WELCOME_NEW_FILE_AUTOMATION_ID,
)
from ..win32 import Win32
from .capture import cdp_page_png, composite_web, free_port, web_content_present
from .matrix import (
    CJK_COMPANION_FONT_LOADED,
    CJK_COMPANION_FONT_NAME,
    CJK_COMPANION_FONT_UNAVAILABLE,
    CJK_OPTICS_ENV,
    CJK_OPTICS_STATE,
    CONFLICT_EDIT_TEXT,
    CONTEXT_SOURCE_TOGGLE,
    EMPTY_STATES,
    EXTERNAL_TEXT,
    NEW_DOCUMENT_TEXT,
    ORDINARY_EDIT_TEXT,
    PLAN_HEADING,
    PLAN_NAME,
    PROFILE_REMOVAL_SECONDS,
    RECEIPT_SCHEMA,
    REVIEW_ANSWER_TIMEOUT_SECONDS,
    REVIEW_FIRST_QUESTION,
    REVIEW_STATES,
    STALE_EDIT_TEXT,
    UI_TIMEOUT,
    UNTITLED,
    VIEWPORTS,
    VK_END,
    Cell,
    ReviewServer,
    SourceBinding,
    VisualFailure,
    color_distance,
    expected_background,
    fixture,
    physical_viewport,
    state_code,
    utc_now,
    write_settings,
)


def _visual_pkg() -> Any:
    return sys.modules[__package__ or "scripts.markturbo_tools.native.visual"]


class VisualHarness(NativeHarness):
    """The native acceptance harness's UIA steps, driving one cell to its state."""

    def __init__(self, *args: Any, credential: str | None = None) -> None:
        super().__init__(*args)
        self._credential = credential
        self.consent_holds = 0

    def record_consent_attempt(self, attempt: int) -> None:
        """The receipt's content-free count of pointer holds a Review needed."""
        self.consent_holds = attempt

    def openai_api_key_for_child(self) -> str | None:
        return self._credential

    def require(
        self,
        app: RunningApp,
        automation_id: str,
        code: str,
        control_type: str = "Button",
        timeout: float | None = None,
    ) -> Any:
        return self.find_control(
            app, automation_id, control_type, code, f"{code}_UIA_CONTRACT_MISMATCH", timeout
        )

    def present(
        self, app: RunningApp, automation_id: str, control_type: str = "Button"
    ) -> bool:
        return (
            self.control_by_id(
                app.hwnd, automation_id, control_type, "STATE_UIA_CONTRACT_MISMATCH"
            )
            is not None
        )

    def press(self, app: RunningApp, automation_id: str, code: str) -> None:
        control = self.require(app, automation_id, f"{code}_MISSING")
        self.invoke_control(control, f"{code}_INVOKE_FAILED")

    def wait_text(
        self, app: RunningApp, name: str, code: str, timeout: float | None = None
    ) -> None:
        self.wait_name(app, name, "Text", code, timeout)

    def wait_title(self, app: RunningApp, title: str, code: str) -> None:
        visual = _visual_pkg()

        def named() -> bool:
            control = self.control_by_id(
                app.hwnd, TITLE_FILE_AUTOMATION_ID, "Button", f"{code}_UIA_CONTRACT_MISMATCH"
            )
            return control is not None and control.element_info.name == title

        visual.wait_until(named, self.ui_timeout, code, interval=0.05)

    def shows_text(self, app: RunningApp, text: str) -> bool:
        for control in app.window.descendants():
            try:
                if text in (control.element_info.name or ""):
                    return True
            except Exception:  # noqa: BLE001 - UIA element can go stale
                continue
        return False

    def type_at_end(self, app: RunningApp, text: str) -> None:
        visual = _visual_pkg()
        self.focus_editor(app)
        self.win32.wait_frames()
        self.win32.send_shortcut(app.hwnd, VK_END)
        self.win32.wait_frames()
        self.win32.send_unicode(app.hwnd, text)
        visual.wait_until(
            lambda: self.shows_text(app, text), self.ui_timeout, "TYPED_EDIT_MISSING"
        )

    def open_document(self, app: RunningApp) -> None:
        self.wait_title(app, PLAN_NAME, "DOCUMENT_NOT_OPEN")
        self.editor_control(app)

    def source_only(self, app: RunningApp) -> None:
        visual = _visual_pkg()
        self.view_command(app, "Edit")
        self.editor_control(app)
        visual.wait_until(
            lambda: not self.name_present(app, PLAN_HEADING, "Text"),
            self.ui_timeout,
            "PREVIEW_STILL_SHOWN",
        )

    def prepare(
        self, app: RunningApp, cell: Cell, plan: Path, server: ReviewServer | None
    ) -> list[str] | dict[str, Any]:
        with phase(state_code(cell.state)):
            return self._plans()[cell.state](app, cell, plan, server)

    def _plans(self) -> dict[str, Callable[..., list[str] | dict[str, Any]]]:
        return {
            "clean-profile-welcome": self.welcome,
            "new-unsaved-document": self.new_unsaved_document,
            "ordinary-edit": self.ordinary_edit,
            "native-preview-or-split": self.split,
            "web-compatibility-preview": self.web_preview,
            "review-loading": self.review,
            "review-result-questions": self.review,
            "review-stale": self.review,
            "effective-agent-context": self.context,
            "external-change-conflict": self.conflict,
            "settings": self.settings_page,
            CJK_OPTICS_STATE: self.cjk_optics,
        }

    def welcome(self, app: RunningApp, *_: Any) -> list[str]:
        self.require(app, WELCOME_NEW_FILE_AUTOMATION_ID, "WELCOME_MISSING")
        if self.present(app, TITLE_FILE_AUTOMATION_ID):
            raise HarnessFailure("DOCUMENT_OPEN")
        return [WELCOME_NEW_FILE_AUTOMATION_ID]

    def new_unsaved_document(self, app: RunningApp, cell: Cell, *_: Any) -> list[str]:
        self.press(app, WELCOME_NEW_FILE_AUTOMATION_ID, "WELCOME_NEW_FILE")
        self.wait_title(app, UNTITLED[cell.language], "UNTITLED_TAB_MISSING")
        self.type_at_end(app, NEW_DOCUMENT_TEXT)
        return [TITLE_FILE_AUTOMATION_ID, "editor"]

    def ordinary_edit(self, app: RunningApp, *_: Any) -> list[str]:
        self.wait_title(app, PLAN_NAME, "DOCUMENT_NOT_OPEN")
        self.source_only(app)
        self.type_at_end(app, ORDINARY_EDIT_TEXT)
        return [TITLE_FILE_AUTOMATION_ID, VIEW_BUTTON_AUTOMATION_ID, "editor"]

    def split(self, app: RunningApp, *_: Any) -> list[str]:
        self.wait_title(app, PLAN_NAME, "DOCUMENT_NOT_OPEN")
        self.view_command(app, "Split")
        self.editor_control(app)
        self.wait_text(app, PLAN_HEADING, "PREVIEW_MISSING")
        return [TITLE_FILE_AUTOMATION_ID, VIEW_BUTTON_AUTOMATION_ID, "editor", "preview"]

    def web_preview(self, app: RunningApp, *_: Any) -> list[str]:
        self.wait_title(app, PLAN_NAME, "DOCUMENT_NOT_OPEN")
        self.set_compatibility(app, True)
        self.view_command(app, "Preview")
        self.require(app, WEB_VIEW_AUTOMATION_ID, "WEB_VIEW_MISSING", "Group")
        return [
            TITLE_FILE_AUTOMATION_ID,
            MENU_WEB_AUTOMATION_ID,
            VIEW_BUTTON_AUTOMATION_ID,
            WEB_VIEW_AUTOMATION_ID,
        ]

    def context(self, app: RunningApp, cell: Cell, *_: Any) -> list[str]:
        self.open_document(app)
        self.menu_command(app, MENU_CONTEXT_AUTOMATION_ID)
        self.require(app, CONTEXT_CLOSE_AUTOMATION_ID, "CONTEXT_FIELD_MISSING")
        self.wait_name(
            app, CONTEXT_SOURCE_TOGGLE[cell.language], "CheckBox", "CONTEXT_SOURCE_MISSING"
        )
        return [
            TITLE_FILE_AUTOMATION_ID,
            MENU_CONTEXT_AUTOMATION_ID,
            CONTEXT_CLOSE_AUTOMATION_ID,
            "context-source-toggle",
        ]

    def conflict(self, app: RunningApp, _cell: Cell, plan: Path, _server: Any) -> list[str]:
        self.open_document(app)
        self.source_only(app)
        self.type_at_end(app, CONFLICT_EDIT_TEXT)
        plan.write_text(EXTERNAL_TEXT, encoding="utf-8", newline="\n")
        self.menu_command(app, MENU_SAVE_AUTOMATION_ID)
        self.require(app, CONFLICT_KEEP_MINE_AUTOMATION_ID, "CONFLICT_BANNER_MISSING")
        if plan.read_text(encoding="utf-8") != EXTERNAL_TEXT:
            raise HarnessFailure("SAVE_OVERWROTE_EXTERNAL_CHANGE")
        return [TITLE_FILE_AUTOMATION_ID, MENU_SAVE_AUTOMATION_ID, CONFLICT_KEEP_MINE_AUTOMATION_ID]

    def settings_page(self, app: RunningApp, *_: Any) -> list[str]:
        self.menu_command(app, MENU_SETTINGS_AUTOMATION_ID)
        self.require(app, SETTINGS_CLOSE_AUTOMATION_ID, "SETTINGS_PAGE_MISSING")
        return [MENU_SETTINGS_AUTOMATION_ID, SETTINGS_CLOSE_AUTOMATION_ID]

    def cjk_optics(
        self, app: RunningApp, _cell: Cell, _plan: Path, _server: Any
    ) -> dict[str, Any]:
        """The Goal 17 comparison view, proven by its own ids and font."""
        visual = _visual_pkg()
        self.require(app, CJK_OPTICS_AUTOMATION_ID, "CJK_OPTICS_VIEW_MISSING", "Group")
        for variant_id, _ in CJK_OPTICS_VARIANTS:
            self.require(app, variant_id, "CJK_OPTICS_VARIANT_GROUP_MISSING", "Group")
        visual.wait_until(
            lambda: self.shows_text(app, "CJK optical sizing"),
            UI_TIMEOUT,
            "CJK_OPTICS_VIEW_MISSING",
            interval=0.1,
        )
        require_companion_font_loaded(self, app)
        expected_names = (
            "中文",
            "Latin",
            "かな",
            "한글",
            *(label for _, label in CJK_OPTICS_VARIANTS),
        )
        visual.wait_until(
            lambda: all(self.shows_text(app, name) for name in expected_names),
            UI_TIMEOUT,
            "CJK_OPTICS_VARIANTS_MISSING",
            interval=0.1,
        )
        return {
            "comparison_view": CJK_OPTICS_AUTOMATION_ID,
            "variant_ids": [variant_id for variant_id, _ in CJK_OPTICS_VARIANTS],
            "paragraph_visible": True,
            "companion_font_loaded": True,
        }

    def review(
        self, app: RunningApp, cell: Cell, _plan: Path, server: ReviewServer | None
    ) -> list[str]:
        visual = _visual_pkg()
        if server is None:
            raise HarnessFailure("REVIEW_SERVER_MISSING")
        self.open_document(app)
        self.press(app, TITLE_REVIEW_AUTOMATION_ID, "TITLE_REVIEW")
        send = self.require(app, CONSENT_SEND_AUTOMATION_ID, "CONSENT_CARD_MISSING")
        if server.request_count or server.refusal:
            raise HarnessFailure("REVIEW_REQUEST_BEFORE_CONSENT")
        server.allow()

        def sent() -> None:
            visual.wait_until(
                lambda: server.request_count > 0 or server.refusal,
                visual.REQUEST_SENT_TIMEOUT_SECONDS,
                "REVIEW_REQUEST_NOT_SENT",
            )

        self.consent_holds = self.hold_consent_until_sent(
            app,
            send,
            CONSENT_HOLD_SECONDS,
            "CONSENT_HOLD",
            await_sent=sent,
            card_open=lambda: self.present(app, CONSENT_SEND_AUTOMATION_ID),
            not_sent_code="REVIEW_REQUEST_NOT_SENT",
            on_attempt=self.record_consent_attempt,
        )
        if server.refusal:
            raise HarnessFailure(server.refusal)
        markers = [TITLE_REVIEW_AUTOMATION_ID, CONSENT_SEND_AUTOMATION_ID]
        if cell.state == "review-loading":
            self.require(app, REVIEW_CANCEL_AUTOMATION_ID, "REVIEW_LOADING_MISSING")
            return [*markers, REVIEW_CANCEL_AUTOMATION_ID]
        self.wait_text(
            app, REVIEW_FIRST_QUESTION, "REVIEW_RESULT_MISSING", REVIEW_ANSWER_TIMEOUT_SECONDS
        )
        self.require(app, REVIEW_ANSWER_INPUT_AUTOMATION_ID, "REVIEW_ANSWER_INPUT_MISSING", "Edit")
        markers += ["review-question", REVIEW_ANSWER_INPUT_AUTOMATION_ID]
        if cell.state == "review-result-questions":
            return markers
        self.type_at_end(app, STALE_EDIT_TEXT)
        self.require(app, REVIEW_AGAIN_AUTOMATION_ID, "REVIEW_STALE_MISSING")
        if not self.name_present(app, REVIEW_FIRST_QUESTION, "Text"):
            raise HarnessFailure("REVIEW_STALE_RESULT_GONE")
        return [*markers, REVIEW_AGAIN_AUTOMATION_ID]


@contextlib.contextmanager
def child_environment(overrides: dict[str, str]) -> Iterator[None]:
    """`overrides` in this process's environment while a launch copies it."""
    previous = {name: os.environ.get(name) for name in overrides}
    os.environ.update(overrides)
    try:
        yield
    finally:
        for name, value in previous.items():
            if value is None:
                os.environ.pop(name, None)
            else:
                os.environ[name] = value


def stop_profile_browsers(profile: Path) -> None:
    """End WebView2 browser processes serving `profile`'s WebView2 folder."""
    script = (
        "Get-CimInstance Win32_Process -Filter \"Name='msedgewebview2.exe'\" | "
        "Where-Object { $_.CommandLine -and $_.CommandLine.IndexOf("
        "$env:MARKTURBO_GOAL09_PROFILE, [StringComparison]::OrdinalIgnoreCase) -ge 0 } | "
        "ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }"
    )
    try:
        subprocess.run(
            ["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
            env={**os.environ, "MARKTURBO_GOAL09_PROFILE": str(profile)},
            capture_output=True,
            timeout=30,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        pass


def remove_profile(profile: Path, timeout: float = PROFILE_REMOVAL_SECONDS) -> None:
    """Delete a cell's profile; stop any lingering WebView2 browser if needed."""
    visual = _visual_pkg()

    def removed() -> bool:
        visual.shutil.rmtree(profile, ignore_errors=True)
        return not profile.exists()

    for attempt in (1, 2):
        try:
            visual.wait_until(removed, timeout, "PROFILE_NOT_REMOVED", interval=0.25)
            return
        except HarnessFailure:
            if attempt == 1:
                visual.stop_profile_browsers(profile)
                continue
            raise


def companion_font_data_dir() -> Path:
    override = os.environ.get("MARKTURBO_DATA_DIR")
    if override is not None and override.strip():
        root = Path(override.strip())
        if root.is_absolute():
            return root
        raise HarnessBlocked("CJK_COMPANION_DATA_DIR_UNAVAILABLE")
    if sys.platform != "win32":
        raise HarnessBlocked("CJK_COMPANION_DATA_DIR_UNAVAILABLE")

    class Guid(ctypes.Structure):
        _fields_ = [
            ("data1", ctypes.c_uint32),
            ("data2", ctypes.c_uint16),
            ("data3", ctypes.c_uint16),
            ("data4", ctypes.c_ubyte * 8),
        ]

    folder_id = Guid(
        0xF1B32785,
        0x6FBA,
        0x4FCF,
        (ctypes.c_ubyte * 8)(0x9D, 0x55, 0x7B, 0x8E, 0x7F, 0x15, 0x70, 0x91),
    )
    path = ctypes.c_void_p()
    try:
        shell32 = ctypes.WinDLL("shell32", use_last_error=True)
        shell32.SHGetKnownFolderPath.argtypes = (
            ctypes.POINTER(Guid),
            wt.DWORD,
            wt.HANDLE,
            ctypes.POINTER(ctypes.c_void_p),
        )
        shell32.SHGetKnownFolderPath.restype = ctypes.c_long
        result = shell32.SHGetKnownFolderPath(
            ctypes.byref(folder_id), 0, None, ctypes.byref(path)
        )
        if result != 0 or not path.value:
            raise HarnessBlocked("CJK_COMPANION_DATA_DIR_UNAVAILABLE")
        return Path(ctypes.wstring_at(path.value)) / "markturbo"
    except HarnessBlocked:
        raise
    except (AttributeError, OSError):
        raise HarnessBlocked("CJK_COMPANION_DATA_DIR_UNAVAILABLE") from None
    finally:
        if path.value:
            ole32 = ctypes.WinDLL("ole32", use_last_error=True)
            ole32.CoTaskMemFree.argtypes = (ctypes.c_void_p,)
            ole32.CoTaskMemFree(path)


def seed_companion_font(capture_data: Path) -> None:
    visual = _visual_pkg()
    source_data = companion_font_data_dir()
    source = source_data / "fonts" / CJK_COMPANION_FONT_NAME
    if not source.is_file():
        raise HarnessBlocked("CJK_COMPANION_FONT_MISSING")
    try:
        destination = capture_data / "fonts" / CJK_COMPANION_FONT_NAME
        destination.parent.mkdir(parents=True, exist_ok=True)
        visual.shutil.copyfile(source, destination)
    except OSError:
        raise HarnessBlocked("CJK_COMPANION_FONT_SEED_FAILED") from None


def require_companion_font_loaded(harness: VisualHarness, app: RunningApp) -> None:
    visual = _visual_pkg()

    def status() -> str | None:
        if harness.shows_text(app, CJK_COMPANION_FONT_LOADED):
            return "loaded"
        if harness.shows_text(app, CJK_COMPANION_FONT_UNAVAILABLE):
            return "unavailable"
        return None

    try:
        result = visual.wait_until(
            status,
            UI_TIMEOUT,
            "CJK_COMPANION_FONT_STATE_MISSING",
            interval=0.1,
        )
    except HarnessFailure as error:
        if error.code == "CJK_COMPANION_FONT_STATE_MISSING":
            raise HarnessBlocked(error.code) from None
        raise
    if result != "loaded":
        raise HarnessBlocked("CJK_COMPANION_FONT_NOT_LOADED")


def capture_cell(
    win32: Win32,
    exe: Path,
    out: Path,
    cell: Cell,
    source: SourceBinding,
    executable: dict[str, Any],
    ui_types: tuple[Any, ...],
    parent_context: Any,
) -> dict[str, Any]:
    visual = _visual_pkg()
    cjk_optics = cell.state == CJK_OPTICS_STATE
    started = utc_now()
    case_root = out / "cells" / cell.cell_id
    case_root.mkdir(parents=True, exist_ok=True)
    for stale in ("capture.png", "failure.png"):
        (case_root / stale).unlink(missing_ok=True)
    prefix = "markturbo-goal17-cjk-" if cjk_optics else "markturbo-goal09-"
    profile = Path(visual.tempfile.mkdtemp(prefix=prefix)).resolve()
    config, data, workspace, codex_home, local_app_data = (
        profile / name
        for name in ("config", "data", "workspace", "codex-home", "local-app-data")
    )
    for directory in (config, data, workspace, codex_home, local_app_data):
        directory.mkdir(parents=True, exist_ok=True)
    plan = fixture(workspace)
    server = (
        visual.ReviewServer(hold=cell.state == "review-loading")
        if cell.state in REVIEW_STATES
        else None
    )
    if server is not None:
        server.start()
    write_settings(config / "settings.toml", cell.mode, cell.language, server)
    overrides = {"CODEX_HOME": str(codex_home), "LOCALAPPDATA": str(local_app_data)}
    if cjk_optics:
        overrides[CJK_OPTICS_ENV] = "1"
    web_port = free_port() if cell.state == "web-compatibility-preview" else None
    if web_port is not None:
        overrides["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = (
            f"--remote-debugging-port={web_port} --remote-allow-origins=*"
        )
    harness = visual.VisualHarness(
        exe,
        profile,
        UI_TIMEOUT,
        win32,
        *ui_types,
        parent_context,
        credential=f"markturbo-goal09-{uuid.uuid4().hex}" if server is not None else None,
    )

    app: RunningApp | None = None
    window: Any = None
    receipt: dict[str, Any] = {
        "schema": RECEIPT_SCHEMA,
        "cell": asdict(cell),
        "cell_id": cell.cell_id,
        "status": "FAILED",
        "started_at": started,
        "source": asdict(source),
        "executable": executable,
    }
    try:
        if cjk_optics:
            seed_companion_font(data)
        with child_environment(overrides):
            app = harness.launch_app(
                None if cell.state in EMPTY_STATES or cjk_optics else plan,
                data,
                config,
                workspace,
                profile / "stderr.log",
            )
        window = visual.AppWindow(win32, app.window)
        focused = window.foreground()
        dpi = int(win32.user32.GetDpiForWindow(window.hwnd))
        width, height = physical_viewport(cell.viewport, dpi)
        window.resize_client(width, height, visual.dpi_awareness()[2])
        markers = harness.prepare(app, cell, plan, server)
        receipt["state_markers"] = markers
        receipt["consent_hold_count"] = None if server is None else harness.consent_holds
        window.park_pointer()
        time.sleep(visual.SETTLE_SECONDS)
        window.resize_client(width, height, visual.dpi_awareness()[2])
        topmost = window.make_topmost()
        accessibility = window.accessibility()
        receipt["accessibility"] = accessibility
        if visual.DEBUG:
            print(f"  accessibility={accessibility}", file=sys.stderr, flush=True)
        if accessibility["unnamed"]:
            raise VisualFailure("ACCESSIBILITY_UNNAMED_CONTROL")
        obstruction = window.obstruction()
        if not obstruction["visible"]:
            raise VisualFailure("CAPTURE_WINDOW_NOT_VISIBLE")
        image = visual.capture_window(window.hwnd)
        if image.size != (width, height):
            raise VisualFailure("CAPTURE_SIZE_MISMATCH")
        web_evidence = None
        if web_port is not None:
            page = cdp_page_png(web_port)
            rect = window.webview_rect()
            image = composite_web(image, page, rect)
            if not web_content_present(image, rect):
                raise VisualFailure("WEBVIEW_CONTENT_MISSING")
            web_evidence = {
                "method": "WebView2 CDP Page.captureScreenshot",
                "page_byte_count": len(page),
                "page_sha256": hashlib.sha256(page).hexdigest(),
                "rect_client_px": list(rect),
            }
        observed = image.getpixel((2, 2))
        expected = expected_background(cell.mode)
        distance = color_distance(observed, expected)
        if distance > 10:
            raise VisualFailure("CAPTURE_EFFECTIVE_MODE_MISMATCH")
        destination = case_root / "capture.png"
        image.save(destination, format="PNG")
        fingerprint = sha256_file(destination)
        receipt.update(
            {
                "status": "CAPTURED",
                "completed_at": utc_now(),
                "viewport": {
                    "name": cell.viewport,
                    "dip": list(VIEWPORTS[cell.viewport]),
                    "dpi": dpi,
                    "client_px": [width, height],
                    "window_px": list(window.window_size()),
                },
                "image": {
                    "width": image.width,
                    "height": image.height,
                    "byte_count": fingerprint.byte_count,
                    "sha256": fingerprint.sha256,
                },
                "capture_method": "PrintWindow+CDP" if web_evidence else "PrintWindow",
                "web_capture": web_evidence,
                "obstruction": {
                    **obstruction,
                    "session_foreground": focused,
                    "topmost_requested": topmost,
                },
                "accessibility": accessibility,
                "effective_mode": {
                    "requested": cell.mode,
                    "background_rgb": list(observed),
                    "expected_rgb": list(expected),
                    "max_channel_distance": distance,
                },
                "review_request_count": None if server is None else server.request_count,
            }
        )
    except (VisualFailure, HarnessFailure, HarnessBlocked) as error:
        receipt["status"] = (
            "BLOCKED"
            if cjk_optics and isinstance(error, HarnessBlocked)
            else "FAILED"
        )
        receipt["reason_code"] = error.code
        if error.detail:
            receipt["failure_type"] = safe_failure_type(error)
        if visual.DEBUG:
            print(f"  {error.code}: {error.detail}", file=sys.stderr, flush=True)
        if window is not None:
            try:
                visual.capture_window(window.hwnd).save(case_root / "failure.png", format="PNG")
            except Exception:  # noqa: BLE001
                pass
    except Exception as error:  # noqa: BLE001 - a cell must not abort the matrix
        receipt["reason_code"] = "CAPTURE_FAILED"
        receipt["failure_type"] = safe_exception_name(error)
        if visual.DEBUG:
            print(f"  {type(error).__name__}: {error}", file=sys.stderr, flush=True)
    finally:
        cleanup_code: str | None = None
        cleanup_type: str | None = None
        try:
            if app is not None:
                harness.reap(app)
            harness.cleanup()
        except HarnessFailure as error:
            cleanup_code = error.code
            cleanup_type = safe_failure_type(error)
        except Exception as error:  # noqa: BLE001
            cleanup_code = "CLEANUP_INTERNAL_FAILURE"
            cleanup_type = safe_exception_name(error)
        if server is not None:
            try:
                server.close()
            except Exception as error:  # noqa: BLE001
                cleanup_code = cleanup_code or "REVIEW_SERVER_CLOSE_FAILED"
                cleanup_type = cleanup_type or safe_exception_name(error)
        try:
            remove_profile(profile)
        except HarnessFailure as error:
            cleanup_code = cleanup_code or error.code
            cleanup_type = cleanup_type or safe_failure_type(error)
        except Exception as error:  # noqa: BLE001
            cleanup_code = cleanup_code or "PROFILE_REMOVAL_FAILED"
            cleanup_type = cleanup_type or safe_exception_name(error)
        if cleanup_code is not None:
            receipt["status"] = "FAILED"
            receipt["reason_code"] = cleanup_code
            receipt["failure_type"] = cleanup_type
        receipt.setdefault("completed_at", utc_now())
        (case_root / "receipt.json").write_text(
            json.dumps(receipt, indent=2, sort_keys=True, ensure_ascii=True) + "\n",
            encoding="utf-8",
        )
    return receipt
