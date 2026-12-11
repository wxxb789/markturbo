"""Fixtures shared by the native harness unit tests; nothing here launches a UI.

It holds the one fake UI Automation layer (`FakeRoot` and the pywinauto-shaped
objects it hands back), the fake editor and process kernel the runtime tests
drive, and the evidence-contract builder registry: one complete PASS record
per native evidence contract, walked by one parametrized suite in
`test_native_evidence.py` and imported back by each goal's test module.
"""

from __future__ import annotations

import hashlib
import struct
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any
from unittest import mock

from scripts.markturbo_tools.native import (
    app as native_app,
    evidence,
    goal02,
    goal02 as HARNESS,
    goal03,
    goal06,
    goal07,
    runtime,
    selectors,
    win32 as native_win32,
)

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


SAME_AS_RAW = object()


class FakeControl:
    def __init__(
        self,
        automation_id: str,
        control_type: str,
        *,
        name: str = "",
        class_name: str = "",
        visible: bool = True,
        enabled: bool = True,
        property_error: BaseException | None = None,
        wrapper_automation_id: object = SAME_AS_RAW,
        wrapper_control_type: object = SAME_AS_RAW,
        value: object = "",
        value_results: list[object] | None = None,
        value_pattern_missing: bool = False,
        click_error: BaseException | None = None,
        bounds: tuple[int, int, int, int] = (0, 0, 10, 10),
    ) -> None:
        self.automation_id = automation_id
        self.control_type = control_type
        self.name = name
        self.class_name = class_name
        self.visible = visible
        self.enabled = enabled
        self.property_error = property_error
        self.wrapper_automation_id = wrapper_automation_id
        self.wrapper_control_type = wrapper_control_type
        self.value = value
        self.value_results = value_results
        self.value_pattern_missing = value_pattern_missing
        self.click_error = click_error
        self.bounds = bounds
        self.click_count = 0
        self.invoke_count = 0
        self.focus_count = 0
        self.keyboard_focus = False
        self.value_pattern_count = 0

    def _property(self, value: str) -> str:
        if self.property_error is not None:
            raise self.property_error
        return value

    @property
    def CurrentAutomationId(self) -> str:
        return self._property(self.automation_id)

    @property
    def CurrentControlType(self) -> str:
        return self._property(self.control_type)

    @property
    def CurrentName(self) -> str:
        return self._property(self.name)

    @property
    def CurrentClassName(self) -> str:
        return self._property(self.class_name)


class FakeElementArray:
    def __init__(self, elements: list[FakeControl], get_error: BaseException | None = None) -> None:
        self.elements = elements
        self.get_error = get_error
        self.get_calls: list[int] = []

    @property
    def Length(self) -> int:
        return len(self.elements)

    def GetElement(self, index: int) -> FakeControl:
        self.get_calls.append(index)
        if self.get_error is not None:
            raise self.get_error
        return self.elements[index]


class FakeRoot:
    def __init__(
        self,
        controls: list[FakeControl] | None = None,
        find_error: BaseException | None = None,
        get_error: BaseException | None = None,
    ) -> None:
        self.controls = [] if controls is None else controls
        self.find_error = find_error
        self.get_error = get_error
        self.find_calls: list[tuple[str, tuple[str, str]]] = []
        self.arrays: list[FakeElementArray] = []

    def FindAll(self, scope: str, condition: tuple[str, str]) -> FakeElementArray:
        self.find_calls.append((scope, condition))
        if self.find_error is not None:
            raise self.find_error
        attribute = {
            "automation-id": "automation_id",
            "control-type": "control_type",
            "name": "name",
        }[condition[0]]
        elements = [
            control for control in self.controls if getattr(control, attribute) == condition[1]
        ]
        array = FakeElementArray(elements, self.get_error)
        self.arrays.append(array)
        return array

    def descendants(self, **_query: str) -> list[FakeControl]:
        raise AssertionError("legacy descendants selector must not be used")


class FakeElementInfo:
    def __init__(self, element: FakeControl | FakeRoot) -> None:
        self.element = element
        if isinstance(element, FakeRoot):
            self.automation_id = ""
            self.control_type = "Window"
            return
        automation_id = getattr(element, "wrapper_automation_id", SAME_AS_RAW)
        control_type = getattr(element, "wrapper_control_type", SAME_AS_RAW)
        self.automation_id = (
            element.automation_id if automation_id is SAME_AS_RAW else automation_id
        )
        self.control_type = element.control_type if control_type is SAME_AS_RAW else control_type

    @property
    def name(self) -> str:
        return self.element.CurrentName


class FakeNoPatternError(Exception):
    pass


class FakeValuePattern:
    def __init__(self, control: FakeControl) -> None:
        self.control = control

    @property
    def CurrentValue(self) -> object:
        if self.control.value_results:
            value = self.control.value_results.pop(0)
        else:
            value = self.control.value
        if isinstance(value, BaseException):
            raise value
        return value


class FakeUIAWrapper:
    def __init__(self, element_info: FakeElementInfo) -> None:
        self.element_info = element_info
        self.control = element_info.element

    def is_visible(self) -> bool:
        return self.control.visible

    def is_enabled(self) -> bool:
        return self.control.enabled

    def click_input(self) -> None:
        self.control.click_count += 1
        if self.control.click_error is not None:
            raise self.control.click_error

    def invoke(self) -> None:
        self.control.invoke_count += 1
        if self.control.click_error is not None:
            raise self.control.click_error

    def set_focus(self) -> None:
        self.control.focus_count += 1
        self.control.keyboard_focus = True

    def has_keyboard_focus(self) -> bool:
        return self.control.keyboard_focus

    def rectangle(self) -> object:
        left, top, right, bottom = self.control.bounds
        return type("Rect", (), {"left": left, "top": top, "right": right, "bottom": bottom})()

    @property
    def iface_value(self) -> FakeValuePattern:
        self.control.value_pattern_count += 1
        if self.control.value_pattern_missing:
            raise FakeNoPatternError()
        return FakeValuePattern(self.control)

    @property
    def iface_toggle(self) -> object:
        return self.control.toggle_pattern


class FakeIUIA:
    def __init__(self) -> None:
        self.UIA_dll = type(
            "UIADll",
            (),
            {
                "UIA_AutomationIdPropertyId": "automation-id",
                "UIA_ControlTypePropertyId": "control-type",
                "UIA_NamePropertyId": "name",
            },
        )()
        self.iuia = self
        self.tree_scope = {"descendants": "descendants"}
        self.known_control_types = {
            name: name for name in ("Button", "Edit", "Group", "TabItem", "Text")
        }
        self.conditions: list[tuple[str, str]] = []

    def CreatePropertyCondition(self, property_id: str, value: str) -> tuple[str, str]:
        condition = (property_id, value)
        self.conditions.append(condition)
        return condition


class FreshRootFactory:
    def __init__(self, roots: list[FakeRoot], roots_by_handle: dict[int, FakeRoot] | None = None) -> None:
        self.roots = roots
        self.roots_by_handle = roots_by_handle or {}
        self.calls = 0
        self.handles: list[int] = []
        self.uia = FakeIUIA()
        self.wrappers: list[FakeUIAWrapper] = []

    def element_info(self, handle_or_element: int | FakeControl) -> FakeElementInfo:
        if not isinstance(handle_or_element, int):
            return FakeElementInfo(handle_or_element)
        self.calls += 1
        self.handles.append(handle_or_element)
        root = self.roots_by_handle.get(handle_or_element)
        if root is None:
            root = self.roots[min(self.calls - 1, len(self.roots) - 1)]
        return FakeElementInfo(root)

    def wrapper(self, element_info: FakeElementInfo) -> FakeUIAWrapper:
        wrapper = FakeUIAWrapper(element_info)
        self.wrappers.append(wrapper)
        return wrapper


def native_harness(
    factory: FreshRootFactory, timeout: float = 1.0, harness_type: type = HARNESS.Goal02Harness
) -> object:
    harness = object.__new__(harness_type)
    harness.uia_element_info_class = factory.element_info
    harness.uia_wrapper_class = factory.wrapper
    harness.iuia_class = lambda: factory.uia
    harness.no_pattern_error_class = FakeNoPatternError
    harness.ui_timeout = timeout
    return harness


def running_app(hwnd: int = 73, exited: bool = False) -> object:
    process = type("Process", (), {"pid": 91, "poll": lambda self: 0 if exited else None})()
    return type("Running", (), {"hwnd": hwnd, "process": process})()


def editor_control() -> FakeControl:
    return FakeControl("", "Edit", name=selectors.EDITOR_NAME)


class FakeEditorWin32:
    """The editor's document behind its own keyboard: Ctrl+A, Ctrl+C, typing."""

    def __init__(self, document: str = "", copies: list[str | None] | None = None) -> None:
        self.document = document
        self.copies = copies
        self.clipboard: str | None = "user clipboard"
        # The clipboard's change count (GetClipboardSequenceNumber).
        self.sequence = 7
        self.shortcuts: list[tuple[int, int]] = []
        self.keys: list[tuple[int, int]] = []
        self.unicode_writes: list[tuple[int, str]] = []
        self.foreground: list[int] = []
        self.frames_waited: list[int] = []
        self.pending_copy = False

    def require_foreground(self, hwnd: int, _timeout: float = 2.0) -> None:
        self.foreground.append(hwnd)

    def wait_frames(self, frames: int = native_win32.FOCUS_SETTLE_FRAMES) -> None:
        self.frames_waited.append(frames)

    def send_shortcut(self, hwnd: int, key: int) -> None:
        self.shortcuts.append((hwnd, key))
        if key == native_win32.VK_C:
            self.pending_copy = True

    def send_shortcuts(self, hwnd: int, keys: tuple[int, ...]) -> None:
        for key in keys:
            self.send_shortcut(hwnd, key)

    def read_clipboard(self, timeout: float | None = None) -> str | None:
        if self.pending_copy:
            self.pending_copy = False
            # nsh-base 0.9.0 copies an empty selection line-wise, so an empty
            # document copies as its one empty line (`editor/commands.rs` `copy`).
            copied = self.copies.pop(0) if self.copies else (self.document or "\n")
            if copied is not None:
                self.clipboard = copied
                self.sequence += 1
        return self.clipboard

    def send_unicode(self, hwnd: int, value: str) -> None:
        self.unicode_writes.append((hwnd, value))
        self.document = value

    def send_key(self, hwnd: int, key: int) -> None:
        self.keys.append((hwnd, key))
        if key == native_win32.VK_BACK:
            self.document = ""


def editor_harness(
    win32: FakeEditorWin32, controls: list[FakeControl] | None = None, timeout: float = 0.1
) -> tuple[object, FakeControl]:
    editor = editor_control()
    harness = native_harness(FreshRootFactory([FakeRoot([editor, *(controls or [])])]), timeout)
    harness.win32 = win32
    harness.read_text_clipboard = win32.read_clipboard
    harness.clipboard_sequence_number = lambda: win32.sequence
    harness.write_text_clipboard = lambda value: setattr(win32, "clipboard", value)
    return harness, editor


class OwnedKernel:
    """Kernel boundary fake: termination requests do not themselves prove exit."""

    JOB, PORT, PROCESS, THREAD = 101, 102, 103, 104

    def __init__(self, fail: str = "") -> None:
        self.fail = fail
        self.events: list[str] = []
        self.opened: set[int] = set()
        self.closed: list[int] = []
        self.parent_exited = False
        self.parent_code = 0
        self.descendant_alive = False
        self.completions = iter((6, 7, native_win32.JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO))
        self.completion_timeouts: list[int] = []

    def _open(self, stage: str, handle: int) -> int:
        self.events.append(stage)
        if self.fail == stage:
            return 0
        self.opened.add(handle)
        return handle

    def CreateJobObjectW(self, *_args):
        return self._open("job", self.JOB)

    def SetInformationJobObject(self, job, kind, value, size):
        assert job == self.JOB
        stage = "limits" if kind == 9 else "associate"
        self.events.append(stage)
        if kind == 9:
            self.limit_flags = value._obj.BasicLimitInformation.LimitFlags
        else:
            assert kind == 7
            assert value._obj.CompletionPort == self.PORT
            assert value._obj.CompletionKey == native_win32.JOB_OBJECT_COMPLETION_KEY
        return self.fail != stage

    def CreateIoCompletionPort(self, *_args):
        return self._open("port", self.PORT)

    def create_suspended_process(self, spec):
        self.events.append("create-suspended")
        if self.fail == "create-suspended":
            raise OSError(5, "synthetic launch failure")
        self.opened.update((self.PROCESS, self.THREAD))
        return self.PROCESS, self.THREAD, 73

    def AssignProcessToJobObject(self, job, process):
        assert (job, process) == (self.JOB, self.PROCESS)
        self.events.append("assign")
        return self.fail != "assign"

    def ResumeThread(self, thread):
        assert thread == self.THREAD
        self.events.append("resume")
        if self.fail == "resume":
            return 0xFFFFFFFF
        self.descendant_alive = True
        return 1

    def post_close(self, hwnd):
        self.events.append("close-window")
        if self.fail != "parent-close":
            self.parent_exited = True

    def WaitForSingleObject(self, handle, timeout):
        assert handle == self.PROCESS, "A job handle is not an exit notification"
        return 0 if self.parent_exited else native_win32.WAIT_TIMEOUT

    def GetExitCodeProcess(self, process, code):
        assert process == self.PROCESS
        code._obj.value = self.parent_code
        return True

    def TerminateProcess(self, process, code):
        assert process == self.PROCESS
        self.events.append("terminate-parent")
        self.parent_exited = True
        self.parent_code = code
        return True

    def TerminateJobObject(self, job, code):
        assert job == self.JOB
        self.events.append("terminate-job")
        return self.fail != "terminate-job"

    def GetQueuedCompletionStatus(self, port, message, key, overlapped, timeout):
        assert port == self.PORT
        self.completion_timeouts.append(timeout)
        if self.fail == "completion":
            self.events.append("completion-timeout")
            return False
        message._obj.value = next(self.completions)
        key._obj.value = native_win32.JOB_OBJECT_COMPLETION_KEY
        self.events.append(f"completion-{message._obj.value}")
        if message._obj.value == native_win32.JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO:
            if not self.parent_exited:
                self.parent_code = 1
            self.parent_exited = True
            self.descendant_alive = False
        return True

    def CloseHandle(self, handle):
        assert handle in self.opened and handle not in self.closed
        self.closed.append(handle)
        if handle == self.JOB:
            self.descendant_alive = False  # Kill-on-close is only a backstop.
        return True


def owned_harness(root, harness_type=native_app.NativeHarness, kernel=None):
    kernel = kernel or OwnedKernel()
    win32 = object.__new__(native_win32.Win32)
    win32.kernel32 = kernel
    win32.create_suspended_process = kernel.create_suspended_process
    win32.post_close = kernel.post_close
    win32.security_context = lambda _pid: runtime.SecurityContext(7, 0x2000, "medium")
    win32.require_foreground = mock.Mock()
    application = mock.Mock()
    application.connect.return_value = application
    application.top_window.return_value.handle = 73
    harness = harness_type(
        root / "app.exe", root, 1.0, win32, mock.Mock(return_value=application),
        None, None, None, None, runtime.SecurityContext(7, 0x2000, "medium"),
    )
    return harness, kernel


def launch_owned(harness):
    return harness.launch_app(None, *harness.case_roots("owned"))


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
