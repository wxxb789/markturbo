"""Goal 09/17 visual capture constants, cell specs, and loopback Review server."""

from __future__ import annotations

import datetime as dt
import json
import os
import subprocess
import tempfile
import threading
from collections.abc import Iterable
from dataclasses import dataclass
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

from ..evidence import credential_target, request_operations, settings_document
from ..runtime import sha256_file


SCHEMA = "markturbo.goal-09-visual-matrix"
RECEIPT_SCHEMA = "markturbo.goal-09-visual-cell"
CJK_OPTICS_STATE = "cjk-optics"
CJK_OPTICS_ENV = "MARKTURBO_GOAL17_CJK_OPTICS"
CJK_COMPANION_FONT_NAME = "SourceHanSansCN-VF.otf"
CJK_COMPANION_FONT_LOADED = "CJK companion font loaded"
CJK_COMPANION_FONT_UNAVAILABLE = "CJK companion font unavailable"
STATES = (
    "clean-profile-welcome",
    "new-unsaved-document",
    "ordinary-edit",
    "native-preview-or-split",
    "web-compatibility-preview",
    "review-loading",
    "review-result-questions",
    "review-stale",
    "effective-agent-context",
    "external-change-conflict",
    "settings",
)
VIEWPORTS = {
    "minimum": (720, 480),
    "default": (1400, 900),
    "wide": (1920, 1080),
}
MODES = ("light", "dark")
LANGUAGES = ("en-us", "zh-cn")
REVIEW_STATES = frozenset(
    {"review-loading", "review-result-questions", "review-stale"}
)
EMPTY_STATES = frozenset({"clean-profile-welcome", "new-unsaved-document", "settings"})
UI_TIMEOUT = 20.0
SETTLE_SECONDS = 1.2
PROFILE_REMOVAL_SECONDS = 3.0
ACTIONABLE_ROLES = frozenset(
    {
        "Button",
        "CheckBox",
        "ComboBox",
        "Edit",
        "Hyperlink",
        "ListItem",
        "MenuItem",
        "RadioButton",
        "Slider",
        "Spinner",
        "TabItem",
        "TreeItem",
    }
)
UNTITLED = {"en-us": "Untitled", "zh-cn": "未命名"}
CONTEXT_SOURCE_TOGGLE = {
    "en-us": "Include context source (unchecked)",
    "zh-cn": "包含 Context 来源（未选择）",
}
VK_END = 0x23

PLAN_NAME = "plan.md"
PLAN_TEXT = (
    "# Release plan\n\nDescribe the next release and list **one** risk.\n\n"
    "- [ ] verify install\n- [ ] verify uninstall\n"
)
PLAN_HEADING = "Release plan"
AGENTS_TEXT = "# Project instructions\n\nKeep answers concise.\n"
NEW_DOCUMENT_TEXT = "# Launch notes"
ORDINARY_EDIT_TEXT = "Ship after the install check passes."
CONFLICT_EDIT_TEXT = "Hold the release until the rollback is rehearsed."
STALE_EDIT_TEXT = "Name the release owner."
EXTERNAL_TEXT = "# Release plan\n\nChanged by another editor.\n"

REVIEW_QUESTIONS = (
    ("Which risk should the plan prioritize?", "high", "It changes the risk section."),
    ("Who signs off on the release?", "medium", "It names the owner of the go decision."),
    ("Is uninstall in scope for this release?", "low", "It decides the second check."),
)
REVIEW_FIRST_QUESTION = REVIEW_QUESTIONS[0][0]
REVIEW_JSON = json.dumps(
    {
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "Plan the release.",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "A release plan.",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": [],
        },
        "findings": [],
        "clarification_questions": [
            {"question": question, "priority": priority, "impact": impact}
            for question, priority, impact in REVIEW_QUESTIONS
        ],
    },
    ensure_ascii=True,
    separators=(",", ":"),
)
REVIEW_PROVIDER = "openai-responses"
REVIEW_MODEL = "goal09-review"
REVIEW_HOLD_SECONDS = 120.0
REVIEW_ANSWER_TIMEOUT_SECONDS = 30.0
THEME_BACKGROUNDS = {
    "light": (0xF2, 0xF0, 0xEB),
    "dark": (0x10, 0x11, 0x13),
}


class VisualFailure(RuntimeError):
    """A cell could not be prepared, observed, or captured."""

    def __init__(self, code: str, detail: str = "") -> None:
        super().__init__(code)
        self.code = code
        self.detail = detail


@dataclass(frozen=True)
class Cell:
    state: str
    language: str
    viewport: str
    mode: str

    @property
    def cell_id(self) -> str:
        return f"{self.language}-{self.state}-{self.viewport}-{self.mode}"


@dataclass(frozen=True)
class SourceBinding:
    head: str
    tree: str
    dirty: bool
    worktree_tree: str | None


def utc_now() -> str:
    return (
        dt.datetime.now(dt.timezone.utc)
        .isoformat(timespec="milliseconds")
        .replace("+00:00", "Z")
    )


def matrix_cells(
    states: Iterable[str] = STATES,
    languages: Iterable[str] = LANGUAGES,
    viewports: Iterable[str] = tuple(VIEWPORTS),
    modes: Iterable[str] = MODES,
) -> list[Cell]:
    """Every requested cell in a stable order."""
    return [
        Cell(state, language, viewport, mode)
        for state in states
        for language in languages
        for viewport in viewports
        for mode in modes
    ]


def cjk_optics_cell() -> Cell:
    return Cell(CJK_OPTICS_STATE, "zh-cn", "default", "light")


def state_code(state: str) -> str:
    """The reason-code prefix of a state's own failures."""
    return state.upper().replace("-", "_")


def git(*args: str) -> str:
    result = subprocess.run(["git", *args], capture_output=True, text=True, check=False)
    if result.returncode:
        raise VisualFailure("SOURCE_BINDING_FAILED")
    return result.stdout.strip()


def source_binding(require_clean: bool) -> SourceBinding:
    head = git("rev-parse", "HEAD")
    tree = git("rev-parse", "HEAD^{tree}")
    dirty = bool(git("status", "--porcelain", "--untracked-files=normal"))
    worktree_tree = None
    if dirty and require_clean:
        raise VisualFailure("SOURCE_TREE_DIRTY")
    if dirty:
        with tempfile.TemporaryDirectory(prefix="markturbo-tree-") as temporary:
            index = Path(temporary) / "index"
            environment = os.environ.copy()
            environment["GIT_INDEX_FILE"] = str(index)
            for command in (["read-tree", "HEAD"], ["add", "-A"], ["write-tree"]):
                result = subprocess.run(
                    ["git", *command],
                    capture_output=True,
                    text=True,
                    check=False,
                    env=environment,
                )
                if result.returncode:
                    raise VisualFailure("SOURCE_TREE_HASH_FAILED")
            worktree_tree = result.stdout.strip()
    return SourceBinding(head, tree, dirty, worktree_tree)


def executable_binding(path: Path) -> dict[str, Any]:
    if not path.is_file():
        raise VisualFailure("EXECUTABLE_MISSING")
    fingerprint = sha256_file(path)
    return {
        "name": path.name,
        "byte_count": fingerprint.byte_count,
        "sha256": fingerprint.sha256,
    }


def physical_viewport(name: str, dpi: int) -> tuple[int, int]:
    dip_width, dip_height = VIEWPORTS[name]
    return round(dip_width * dpi / 96.0), round(dip_height * dpi / 96.0)


def expected_background(mode: str) -> tuple[int, int, int]:
    return THEME_BACKGROUNDS[mode]


def color_distance(left: tuple[int, int, int], right: tuple[int, int, int]) -> int:
    return max(abs(a - b) for a, b in zip(left, right))


def review_response_body() -> bytes:
    """One completed Responses object carrying `REVIEW_JSON`."""
    return json.dumps(
        {
            "id": "resp-goal09-review",
            "object": "response",
            "status": "completed",
            "model": REVIEW_MODEL,
            "output": [
                {
                    "type": "message",
                    "id": "msg-goal09-review",
                    "role": "assistant",
                    "content": [
                        {"type": "output_text", "text": REVIEW_JSON, "annotations": []}
                    ],
                }
            ],
        },
        ensure_ascii=True,
        separators=(",", ":"),
    ).encode("utf-8")


def credential_identity(port: int) -> str:
    return credential_target(f"http://127.0.0.1:{port}/v1/", REVIEW_PROVIDER)


class ReviewServer:
    """A loopback OpenAI Responses endpoint for the three Review cells."""

    def __init__(self, hold: bool) -> None:
        self.hold = hold
        self.consented = threading.Event()
        self.release = threading.Event()
        self._lock = threading.Lock()
        self._request_count = 0
        self._refusal: str | None = None
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), self._handler())
        self.server.daemon_threads = True
        self.thread = threading.Thread(
            target=self.server.serve_forever, name="goal09-review", daemon=True
        )

    @property
    def port(self) -> int:
        return int(self.server.server_address[1])

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}/v1/"

    @property
    def request_count(self) -> int:
        with self._lock:
            return self._request_count

    @property
    def refusal(self) -> str | None:
        with self._lock:
            return self._refusal

    def allow(self) -> None:
        self.consented.set()

    def start(self) -> None:
        self.thread.start()

    def close(self) -> None:
        self.release.set()
        self.server.shutdown()
        self.server.server_close()

    def _refuse(self, code: str) -> None:
        with self._lock:
            self._refusal = self._refusal or code

    def _handler(self) -> type[BaseHTTPRequestHandler]:
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_args: Any) -> None:
                return

            def _reply(self, status: int, body: bytes = b"") -> None:
                try:
                    self.send_response(status)
                    self.send_header("content-type", "application/json")
                    self.send_header("content-length", str(len(body)))
                    self.send_header("connection", "close")
                    self.end_headers()
                    self.wfile.write(body)
                except (BrokenPipeError, ConnectionResetError):
                    return

            def do_POST(self) -> None:  # noqa: N802 - stdlib handler name
                length = int(self.headers.get("content-length", "0"))
                body = self.rfile.read(length)
                if self.path != "/v1/responses":
                    outer._refuse("REVIEW_REQUEST_PATH_MISMATCH")
                    self._reply(404)
                    return
                if not outer.consented.is_set():
                    outer._refuse("REVIEW_REQUEST_BEFORE_CONSENT")
                    self._reply(409)
                    return
                try:
                    parsed = json.loads(body)
                except (json.JSONDecodeError, UnicodeDecodeError):
                    parsed = None
                if request_operations(parsed) != ["read_only_review"]:
                    outer._refuse("REVIEW_REQUEST_NOT_READ_ONLY")
                    self._reply(409)
                    return
                with outer._lock:
                    outer._request_count += 1
                if outer.hold:
                    outer.release.wait(REVIEW_HOLD_SECONDS)
                self._reply(200, review_response_body())

        return Handler


def write_settings(path: Path, mode: str, language: str, server: ReviewServer | None) -> None:
    scalars: dict[str, str | bool] = {"theme": mode, "language": language}
    if server is not None:
        scalars.update(
            {
                "model-provider": REVIEW_PROVIDER,
                "model-name": REVIEW_MODEL,
                "model-base-url": server.base_url,
                "model-environment-key-identity": credential_identity(server.port),
            }
        )
    path.write_bytes(settings_document(scalars))


def fixture(workspace: Path) -> Path:
    workspace.mkdir(parents=True, exist_ok=True)
    (workspace / "AGENTS.md").write_text(AGENTS_TEXT, encoding="utf-8", newline="\n")
    plan = workspace / PLAN_NAME
    plan.write_text(PLAN_TEXT, encoding="utf-8", newline="\n")
    (workspace / "other.md").write_text("# Other\n", encoding="utf-8", newline="\n")
    return plan
