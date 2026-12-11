"""Save As picker discovery, overwrite dialog, and foreground-return tests for Goal 03."""

from __future__ import annotations

import hashlib
import json
import shutil
import tempfile
import tomllib
import unittest
from collections.abc import Callable
from pathlib import Path
from typing import Any
from unittest import mock

from markturbo_tools.native import goal03 as HARNESS, selectors, win32 as native_win32
from markturbo_tools.native import app as native_app, runtime, win32 as native_win32

from ._native_support import (
    FakeControl,
    FakeRoot,
    FreshRootFactory,
    fingerprint,
    goal03_complete as complete,
    goal03_evidence as valid_evidence,
    native_harness,
    process_context,
    sample_observation,
)

BUILD_LAUNCH_SPEC = native_win32.build_launch_spec
CASE_FIRST_USE = HARNESS.CASE_FIRST_USE
DOCUMENT_SENTINEL = HARNESS.DOCUMENT_SENTINEL
HARNESS_FAILURE = runtime.HarnessFailure
HAS_UNICODE_CLIPBOARD_TEXT = native_win32.has_unicode_clipboard_text
REQUIRED_CASE_IDS = HARNESS.REQUIRED_CASE_IDS
VALIDATE_EVIDENCE = HARNESS.validate_evidence
GOAL_03_HARNESS = HARNESS.Goal03Harness




class SaveAsPickerTests(unittest.TestCase):
    """The picker is the process's visible task dialog whose filename combo
    holds one ready Edit; nsh 0.9.0 owns it by the focused visible window
    (`presenting::window_for`), so the harness searches the process's task
    dialogs instead of one owner handle. The picker's nested overwrite
    confirmation is the task dialog the picker itself owns."""

    MAIN = 73
    PICKER = 11404732
    PROMPT = 7276972

    @staticmethod
    def edit() -> mock.Mock:
        edit = mock.Mock()
        edit.element_info.automation_id = "1001"
        edit.element_info.control_type = "Edit"
        edit.is_visible.return_value = True
        edit.is_enabled.return_value = True
        return edit

    @classmethod
    def combo(cls) -> mock.Mock:
        combo = mock.Mock()
        combo.descendants.return_value = [cls.edit()]
        return combo

    @classmethod
    def harness(
        cls,
        *,
        process_dialogs: list[int],
        nested: dict[int, list[int]],
        combos: dict[int, mock.Mock | None],
        buttons: dict[tuple[int, str], mock.Mock] | None = None,
        foreground: int | None = None,
    ) -> tuple[HARNESS.Goal03Harness, list[tuple[int, int | None]]]:
        harness = object.__new__(HARNESS.Goal03Harness)
        harness.ui_timeout = 0.05
        calls: list[tuple[int, int | None]] = []
        expected_foreground = cls.MAIN if foreground is None else foreground

        class Win32:
            def __init__(self) -> None:
                self.activations: list[int] = []
                self.foreground_requests: list[int] = []
                self.recovery_requests = 0

            def task_dialogs(self, process_id: int, owner_hwnd: int | None = None) -> list[int]:
                calls.append((process_id, owner_hwnd))
                if owner_hwnd is None:
                    return list(process_dialogs)
                return list(nested.get(owner_hwnd, []))

            def foreground_window(self) -> int:
                return expected_foreground

            def wait_foreground_recovery(self) -> None:
                self.recovery_requests += 1

            def require_foreground(self, hwnd: int, timeout: float) -> None:
                self.foreground_requests.append(hwnd)
                if expected_foreground != hwnd:
                    self._activate(hwnd, timeout)

            def _activate(self, hwnd: int, _timeout: float) -> None:
                self.activations.append(hwnd)

        harness.win32 = Win32()
        served = buttons or {}

        def control_by_id(
            hwnd: int, automation_id: str, control_type: str, _code: str,
            expected_name: str | None = None, expected_class_name: str | None = None,
        ) -> mock.Mock | None:
            if automation_id == "FileNameControlHost":
                return combos.get(hwnd)
            return served.get((hwnd, automation_id))

        harness.control_by_id = control_by_id
        return harness, calls

    def app(self) -> object:
        return type("App", (), {"hwnd": self.MAIN, "process": type("P", (), {"pid": 4242})()})()

    def test_picker_is_found_by_process_when_its_owner_is_a_hidden_surface_window(self) -> None:
        # The live arrangement: visible #32770 of the process, owned by a
        # hidden NshWindow; no task dialog is owned by the main window.
        combo = self.combo()
        harness, calls = self.harness(
            process_dialogs=[self.PICKER], nested={}, combos={self.PICKER: combo}
        )
        hwnd, edit = harness.common_file_dialog(self.app())

        self.assertEqual(hwnd, self.PICKER)
        self.assertIs(edit, combo.descendants.return_value[0])
        self.assertEqual(calls, [(4242, None)])

    def test_nested_overwrite_prompt_is_skipped_while_the_picker_waits(self) -> None:
        harness, _calls = self.harness(
            process_dialogs=[self.PICKER, self.PROMPT],
            nested={self.PROMPT: []},
            combos={self.PICKER: self.combo(), self.PROMPT: None},
        )
        hwnd, _edit = harness.common_file_dialog(self.app())
        self.assertEqual(hwnd, self.PICKER)

    def test_two_ready_pickers_are_a_contract_mismatch(self) -> None:
        harness, _calls = self.harness(
            process_dialogs=[self.PICKER, self.PROMPT],
            nested={},
            combos={self.PICKER: self.combo(), self.PROMPT: self.combo()},
        )
        with self.assertRaises(HARNESS_FAILURE) as raised:
            harness.common_file_dialog(self.app())
        self.assertEqual(raised.exception.code, "MULTIPLE_SAVE_AS_FILE_DIALOGS")

    def test_no_picker_times_out_with_the_dialog_code(self) -> None:
        harness, _calls = self.harness(process_dialogs=[], nested={}, combos={})
        with self.assertRaises(HARNESS_FAILURE) as raised:
            harness.common_file_dialog(self.app())
        self.assertEqual(raised.exception.code, "SAVE_AS_FILE_DIALOG_TIMEOUT")

    def test_overwrite_confirmation_is_the_dialog_the_picker_owns(self) -> None:
        yes = mock.Mock()
        no = mock.Mock()
        harness, calls = self.harness(
            process_dialogs=[self.PICKER, self.PROMPT],
            nested={self.PICKER: [self.PROMPT]},
            combos={},
            buttons={(self.PROMPT, "CommandButton_6"): yes, (self.PROMPT, "CommandButton_7"): no},
        )

        found = harness.native_overwrite_confirmation(self.app(), self.PICKER)

        self.assertEqual(found, {"Yes": yes, "No": no})
        self.assertEqual(calls, [(4242, self.PICKER)])

    def test_overwrite_confirmation_reports_a_closed_picker(self) -> None:
        harness, _calls = self.harness(process_dialogs=[], nested={}, combos={})
        with self.assertRaises(HARNESS_FAILURE) as raised:
            harness.native_overwrite_confirmation(self.app(), self.PICKER)
        self.assertEqual(raised.exception.code, "NATIVE_OVERWRITE_CONFIRMATION_MISSING")

    def test_a_closed_picker_is_timed_from_the_issued_input(self) -> None:
        # The picker is gone and the app is in front before the harness
        # samples at all: no sample before the input was issued may claim
        # that run, so the return is timed from the input's issue to the
        # first sample after it.
        main = self.MAIN
        harness, _now, events = self.sampling_harness(lambda _t: main, lambda _t: [])

        returned_ms = self.save_replace(harness)

        self.assertAlmostEqual(returned_ms, 25.0, places=6)
        self.assertEqual(
            [event[0] for event in events],
            ["rectangle:yes", "rectangle:yes", "dialogs", "foreground", "dialogs",
             "foreground", "move_cursor", "send_inputs", "dialogs", "foreground",
             "dialogs", "foreground"],
        )
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    @staticmethod
    def sampling_harness(
        foreground: Callable[[float], int],
        dialogs: Callable[[float], list[int]],
        *,
        ui_timeout: float = 15.0,
        issue_after: float = 0.0,
        dialog_latency: float | Callable[[float], float] = 0.0,
        bounds: tuple[int, int, int, int] = (100, 40, 264, 76),
        press_failure: BaseException | None = None,
    ) -> tuple[HARNESS.Goal03Harness, dict[str, float], list[tuple[Any, ...]]]:
        """A harness over scripted foreground/dialog timelines and a fake
        clock whose zero is the moment the sampler arms its closing input, kept
        in `now['origin']`: the scripts and events below are sampler time,
        while `now['value']` keeps the raw clock, so the overwrite button's own
        settle shows as the offset the scripts never see. The closing input
        never runs on a real thread: it is queued by `start_closing_input` and
        issued by the sampler's own `sleep` once sampler time reaches
        `issue_after`, so the click's waits and the desktop they open live in
        the scripted timeline and stay deterministic; a sleep before the
        arming leaves the origin to the sampler's next read, so its baseline
        sample and its first loop sample read the same sampler time.
        `dialog_latency` is what the picker enumeration costs, a constant or
        a function of sampler time. The fake overwrite buttons are
        `bounds` wide and refuse any touch while the closing input runs; the
        press inherits the real `click_at` over this fake's pointer
        primitives, so the prompt's UIA stays on this thread and the worker
        reaches Win32 alone. `press_failure` is raised by the press."""
        now = {"value": 0.0, "origin": 0.0}
        events: list[tuple[Any, ...]] = []
        pending: list[Callable[[], None]] = []
        closing = {"active": False}
        armed = {"value": False}
        stale = {"value": False}
        harness = object.__new__(HARNESS.Goal03Harness)
        harness.ui_timeout = ui_timeout

        def elapsed() -> float:
            return round(now["value"] - now["origin"], 9)

        def begin_sample() -> None:
            if not armed["value"] and stale["value"]:
                now["origin"] = now["value"]
                stale["value"] = False

        def run(issue: Callable[[], None]) -> None:
            closing["active"] = True
            try:
                issue()
            finally:
                closing["active"] = False

        class Button:
            def __init__(self, name: str) -> None:
                self.name = name

            def touch(self, kind: str) -> None:
                if closing["active"]:
                    raise AssertionError(f"{kind} on the closing input: {self.name}")
                events.append((f"{kind}:{self.name}", elapsed()))

            def rectangle(self) -> Any:
                self.touch("rectangle")
                left, top, right, bottom = bounds
                return type(
                    "Rect",
                    (),
                    {"left": left, "top": top, "right": right, "bottom": bottom},
                )()

            def click_input(self) -> None:
                self.touch("click_input")

        class Win32(native_win32.Win32):
            def __init__(self) -> None:
                self.activations: list[int] = []
                self.foreground_requests: list[int] = []
                self.recovery_requests = 0

            def task_dialogs(
                self, _process_id: int, _owner_hwnd: int | None = None
            ) -> list[int]:
                begin_sample()
                now["value"] += (
                    dialog_latency(elapsed()) if callable(dialog_latency) else dialog_latency
                )
                events.append(("dialogs", elapsed()))
                return list(dialogs(elapsed()))

            def foreground_window(self) -> int:
                begin_sample()
                events.append(("foreground", elapsed()))
                return foreground(elapsed())

            def wait_foreground_recovery(self) -> None:
                self.recovery_requests += 1

            def require_foreground(self, hwnd: int, timeout: float) -> None:
                self.foreground_requests.append(hwnd)
                self._activate(hwnd, timeout)

            def _activate(self, hwnd: int, _timeout: float) -> None:
                self.activations.append(hwnd)

            def send_key(self, _hwnd: int, _key: int) -> None:
                events.append(("key", elapsed()))

            def move_cursor(self, x: int, y: int) -> None:
                if not closing["active"]:
                    raise AssertionError("pointer moved outside the closing input")
                events.append(("move_cursor", elapsed(), x, y))

            def send_inputs(self, inputs: list[Any]) -> None:
                if not closing["active"]:
                    raise AssertionError("input sent outside the closing input")
                events.append(
                    ("send_inputs", elapsed(), [item.mi.dwFlags for item in inputs])
                )
                if press_failure is not None:
                    raise press_failure

        harness.win32 = Win32()
        harness.clock = elapsed

        def start_closing_input(issue: Callable[[], None]) -> Callable[[], None]:
            armed["value"] = True
            now["origin"] = now["value"]
            pending.append(issue)

            def join() -> None:
                while pending:
                    run(pending.pop(0))

            return join

        def sleep(seconds: float) -> None:
            now["value"] += seconds
            if not armed["value"]:
                stale["value"] = True
            if pending and elapsed() >= issue_after:
                run(pending.pop(0))

        harness.start_closing_input = start_closing_input
        harness.sleep = sleep
        harness.type_save_path = lambda _app, _path: SaveAsPickerTests.PROMPT
        harness.native_overwrite_confirmation = lambda _app, _hwnd: {
            "Yes": Button("yes"),
            "No": Button("no"),
        }
        return harness, now, events

    def save_replace(self, harness: HARNESS.Goal03Harness) -> float:
        """Answer Yes for `replace.md` through the real save-path selection."""
        return harness.select_existing_save_path(self.app(), Path("replace.md"), replace=True)

    def test_one_null_sample_then_the_foreground_returns(self) -> None:
        main = self.MAIN
        harness, _now, _events = self.sampling_harness(
            lambda t: 0 if t < 0.05 else main,
            lambda t: [self.PROMPT] if t < 0.05 else [],
        )

        returned_ms = self.save_replace(harness)

        self.assertAlmostEqual(returned_ms, 25.0, places=6)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_focus_that_never_returns_fails_without_activating(self) -> None:
        harness, _now, _events = self.sampling_harness(
            lambda _t: self.PICKER, lambda _t: [], ui_timeout=0.2
        )
        with self.assertRaises(HARNESS_FAILURE) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "PICKER_FOCUS_NOT_RETURNED")
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_desktop_lost_at_fifty_ms_voids_the_observation(self) -> None:
        main = self.MAIN
        harness, now, _events = self.sampling_harness(
            lambda t: main if t >= 1.0 else (0 if t >= 0.05 else self.PICKER),
            lambda t: [] if t >= 1.0 else [self.PROMPT],
        )

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertAlmostEqual(now["value"], 0.575, places=3)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_desktop_that_stays_null_blocks_before_the_focus_timeout(self) -> None:
        main = self.MAIN
        harness, now, _events = self.sampling_harness(
            lambda t: main if t >= 20.0 else 0, lambda _t: []
        )

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertAlmostEqual(now["value"], 0.55, places=2)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_click_waiting_before_its_mouse_event_is_not_a_desktop_loss(self) -> None:
        # The click is issued at 25 ms and its mouse event lands at 451 ms;
        # the foreground is NULL from there to 601 ms. Bounded by the samples
        # on both sides (450 ms to 625 ms) the stretch is under the desktop
        # threshold: the wait before the event is not part of it.
        main = self.MAIN
        harness, _now, _events = self.sampling_harness(
            lambda t: main if t >= 0.601 else (0 if t >= 0.451 else self.PICKER),
            lambda t: [] if t >= 0.601 else [self.PROMPT],
        )

        returned_ms = self.save_replace(harness)

        self.assertAlmostEqual(returned_ms, 600.0, places=6)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_window_taking_the_foreground_before_the_close_voids_the_return(self) -> None:
        main = self.MAIN
        other = 999
        harness, now, _events = self.sampling_harness(
            lambda t: main if 0.025 <= t < 0.05 else (other if t >= 0.05 else self.PICKER),
            lambda t: [] if t >= 0.1 else [self.PROMPT],
            ui_timeout=0.2,
        )

        with self.assertRaises(HARNESS_FAILURE) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "PICKER_FOCUS_NOT_RETURNED")
        self.assertGreater(now["value"], 0.1)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_the_shortcut_is_sent_only_after_the_foreground_returns(self) -> None:
        events: list[tuple[object, ...]] = []
        clock = {"now": 0.0}
        main = self.MAIN
        picker = self.PICKER

        class Win32:
            def __init__(self) -> None:
                self.activations: list[int] = []

            def task_dialogs(self, _process_id: int, _owner_hwnd: int | None = None) -> list[int]:
                return []

            def foreground_window(self) -> int:
                return main if clock["now"] >= 0.4 else picker

            def require_foreground(self, hwnd: int, timeout: float) -> None:
                events.append(("foreground", clock["now"], hwnd))
                if self.foreground_window() != hwnd:
                    self._activate(hwnd, timeout)

            def _activate(self, hwnd: int, _timeout: float) -> None:
                self.activations.append(hwnd)

            def send_inputs(self, inputs: list[object]) -> None:
                events.append(("shortcut", clock["now"], len(inputs)))

        harness = object.__new__(HARNESS.Goal03Harness)
        harness.ui_timeout = 2.0
        harness.win32 = Win32()
        harness.clock = lambda: clock["now"]

        def sleep(seconds: float) -> None:
            clock["now"] += seconds

        def start_closing_input(issue: Callable[[], None]) -> Callable[[], None]:
            issue()
            return lambda: None

        harness.sleep = sleep
        harness.start_closing_input = start_closing_input
        harness.require_source_editor_focus = lambda _app, _code: events.append(
            ("focus", clock["now"])
        )
        app = self.app()

        returned_ms = harness.wait_picker_close(app, self.PROMPT, lambda: None)
        harness.request_save_as_shortcut(app)

        shortcut_at = next(event[1] for event in events if event[0] == "shortcut")
        self.assertEqual([event[0] for event in events], ["focus", "foreground", "shortcut"])
        self.assertGreaterEqual(shortcut_at, 0.4)
        self.assertAlmostEqual(returned_ms, 400.0, places=6)
        self.assertEqual(harness.win32.activations, [])

    def test_a_null_run_of_half_a_second_blocks_even_when_the_close_ends_it(self) -> None:
        # The observed NULL samples span 475 ms, but their non-NULL
        # neighbours bound the stretch at 500 ms; the sample that ends it
        # reads the app's own window and the vanished picker.
        main = self.MAIN
        harness, now, _events = self.sampling_harness(
            lambda t: main if t >= 0.5 else (0 if t >= 0.011 else self.PICKER),
            lambda t: [] if t >= 0.49 else [self.PROMPT],
        )

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertAlmostEqual(now["value"], 0.55, places=3)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_click_that_waits_before_its_event_cannot_hide_a_desktop_loss(self) -> None:
        # The mouse release lands at 310 ms, the foreground is NULL until
        # 820 ms, and only then does the operator's own window return: the
        # sampler issues the click at 25 ms and samples through the wait, so
        # the 500 ms loss BLOCKs before the operator's window can count.
        main = self.MAIN
        harness, now, _events = self.sampling_harness(
            lambda t: main if t >= 0.84 else (0 if t >= 0.31 else self.PICKER),
            lambda t: [] if t >= 0.82 else [self.PROMPT],
        )

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertAlmostEqual(now["value"], 0.85, places=3)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_sample_reads_the_picker_before_the_foreground(self) -> None:
        # The picker enumeration costs 5 ms: a sample at 25 ms reads the main
        # window while the picker is still up and its own enumeration lands
        # after another window took the foreground, so the sample for which
        # the picker is gone reads that other window, not the stale main one.
        main = self.MAIN
        other = 999
        harness, _now, events = self.sampling_harness(
            lambda t: main if t < 0.028 else other,
            lambda t: [self.PROMPT] if t < 0.03 else [],
            dialog_latency=0.005,
            ui_timeout=0.06,
        )

        with self.assertRaises(HARNESS_FAILURE) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "PICKER_FOCUS_NOT_RETURNED")
        self.assertEqual([event[0] for event in events[2:4]], ["dialogs", "foreground"])
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_null_sample_breaks_the_focus_run(self) -> None:
        # The main window holds the foreground at 25 ms, the desktop goes
        # NULL at 50 ms, the picker closes at 100 ms and the main window
        # returns at 150 ms: the return is measured from 150 ms, not from the
        # 25 ms glimpse before the desktop loss.
        main = self.MAIN
        harness, _now, _events = self.sampling_harness(
            lambda t: main if 0.025 <= t < 0.05 or t >= 0.15 else (0 if t >= 0.05 else self.PICKER),
            lambda t: [self.PROMPT] if t < 0.1 else [],
        )

        returned_ms = self.save_replace(harness)

        self.assertAlmostEqual(returned_ms, 125.0, places=6)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_baseline_taken_before_the_worker_bounds_the_null_stretch(self) -> None:
        # The click is issued at 0 ms and the sampler's own thread does not
        # run until 35 ms; the NULL stretch is measured from the baseline
        # sample taken before the worker started, so the 510 ms desktop loss
        # BLOCKs instead of returning 510 ms on the operator's window.
        main = self.MAIN
        harness, now, events = self.sampling_harness(
            lambda t: main if t >= 0.51 else (0 if t >= 0.001 else self.PICKER),
            lambda t: [] if t >= 0.51 else [self.PROMPT],
        )

        def press() -> None:
            events.append(("press", now["value"] - now["origin"]))

        armed = harness.start_closing_input

        def start_closing_input(issue: Callable[[], None]) -> Callable[[], None]:
            join = armed(issue)
            join()
            now["value"] += 0.035
            return lambda: None

        harness.start_closing_input = start_closing_input

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            harness.wait_picker_close(self.app(), self.PROMPT, press)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertEqual(
            events[:3],
            [("dialogs", 0.0), ("foreground", 0.0), ("press", 0.0)],
        )
        self.assertAlmostEqual(now["value"] - now["origin"], 0.51, places=6)

    def test_the_null_threshold_is_measured_after_the_foreground_read(self) -> None:
        # One slow enumeration: it starts at 500 ms and ends at 540 ms, where
        # the foreground reads the app's window again. The 515 ms NULL
        # stretch is measured from that read, so the desktop loss BLOCKs
        # instead of returning 475 ms.
        main = self.MAIN
        harness, now, _events = self.sampling_harness(
            lambda t: main if t >= 0.54 else (0 if t >= 0.026 else self.PICKER),
            lambda t: [self.PROMPT] if t < 0.53 else [],
            dialog_latency=lambda t: 0.04 if t >= 0.5 else 0.0,
        )

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertAlmostEqual(now["value"] - now["origin"], 0.54, places=6)

    def test_no_sample_before_the_issued_input_can_claim_the_return(self) -> None:
        # The picker is gone and the app is in front from the start, and the
        # worker's click lands 100 ms later: the sampler's own success must
        # wait for that issue, so the return is timed from it, never
        # negative.
        main = self.MAIN
        harness, now, events = self.sampling_harness(
            lambda _t: main, lambda _t: [], issue_after=0.1
        )
        armed = harness.start_closing_input

        def start_closing_input(issue: Callable[[], None]) -> Callable[[], None]:
            join = armed(issue)

            def joined() -> None:
                now["value"] += 0.1
                join()

            return joined

        harness.start_closing_input = start_closing_input

        returned_ms = self.save_replace(harness)

        self.assertAlmostEqual(returned_ms, 25.0, places=6)
        self.assertEqual(
            [event[1] for event in events if event[0] == "foreground"],
            [0.0, 0.0, 0.025, 0.05, 0.075, 0.1, 0.125],
        )

    def test_a_foreground_read_before_the_issued_input_does_not_count(self) -> None:
        # The worker issues the picker's Escape between the sample at 25 ms
        # reading the app's window and that sample reading the clock: the
        # reading predates the input, so it cannot claim the return; the
        # desktop then stays NULL and BLOCKs. The injection issues the input,
        # neither `issue_after` nor the join.
        main = self.MAIN
        harness, now, events = self.sampling_harness(
            lambda t: main if t < 0.05 else 0,
            lambda t: [] if t >= 0.02 else [self.PROMPT],
            issue_after=100.0,
            ui_timeout=1.0,
        )
        harness.common_file_dialog = lambda _app: self.PROMPT
        injection: list[Callable[[], None]] = []
        armed = harness.start_closing_input

        def start_closing_input(issue: Callable[[], None]) -> Callable[[], None]:
            armed(issue)
            injection.append(issue)
            return lambda: None

        harness.start_closing_input = start_closing_input
        window = harness.win32.foreground_window

        def foreground_window() -> int:
            value = window()
            if injection and now["value"] - now["origin"] >= 0.025:
                injection.pop(0)()
                now["value"] += 0.001
            return value

        harness.win32.foreground_window = foreground_window

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            harness.select_existing_save_path(self.app(), Path("replace.md"), replace=False)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")
        self.assertEqual(
            events[:7],
            [
                ("click_input:no", 0.0),
                ("dialogs", 0.0),
                ("foreground", 0.0),
                ("dialogs", 0.0),
                ("foreground", 0.0),
                ("dialogs", 0.025),
                ("foreground", 0.025),
            ],
        )
        self.assertEqual(events[7], ("key", 0.025))
        self.assertAlmostEqual(now["value"], 0.526, places=3)
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_blocked_sampler_wins_over_a_failed_input(self) -> None:
        # The desktop is gone for good and the press fails too: the blocked
        # outcome is the environment's, never the click's.
        harness, _now, _events = self.sampling_harness(
            lambda _t: 0,
            lambda _t: [self.PROMPT],
            press_failure=OSError("no input desktop"),
        )

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "FOREGROUND_PERMISSION_DENIED")

    def test_the_closing_input_is_issued_after_the_first_sample(self) -> None:
        harness, _now, events = self.sampling_harness(
            lambda _t: self.PICKER, lambda _t: [self.PROMPT], ui_timeout=0.5
        )

        with self.assertRaises(HARNESS_FAILURE) as raised:
            self.save_replace(harness)

        self.assertEqual(raised.exception.code, "PICKER_FOCUS_NOT_RETURNED")
        self.assertEqual(events[:2], [("rectangle:yes", 0.0), ("rectangle:yes", 0.05)])
        self.assertEqual(
            events[2:6],
            [("dialogs", 0.0), ("foreground", 0.0), ("dialogs", 0.0), ("foreground", 0.0)],
        )
        self.assertEqual(events[6], ("move_cursor", 0.025, 182, 58))
        self.assertEqual(
            events[7],
            ("send_inputs", 0.025,
             [native_win32.MOUSEEVENTF_LEFTDOWN, native_win32.MOUSEEVENTF_LEFTUP]),
        )

    def test_the_worker_presses_raw_win32_at_the_centre_settled_here(self) -> None:
        main = self.MAIN
        harness, now, events = self.sampling_harness(
            lambda t: main if t >= 0.05 else self.PICKER,
            lambda t: [] if t >= 0.05 else [self.PROMPT],
        )

        returned_ms = self.save_replace(harness)

        self.assertAlmostEqual(returned_ms, 25.0, places=6)
        self.assertEqual(now["origin"], 0.05)
        self.assertEqual(
            events,
            [
                ("rectangle:yes", 0.0),
                ("rectangle:yes", 0.05),
                ("dialogs", 0.0),
                ("foreground", 0.0),
                ("dialogs", 0.0),
                ("foreground", 0.0),
                ("move_cursor", 0.025, 182, 58),
                ("send_inputs", 0.025,
                 [native_win32.MOUSEEVENTF_LEFTDOWN, native_win32.MOUSEEVENTF_LEFTUP]),
                ("dialogs", 0.025),
                ("foreground", 0.025),
                ("dialogs", 0.05),
                ("foreground", 0.05),
            ],
        )
        self.assertEqual(harness.win32.recovery_requests, 0)
        self.assertEqual(harness.win32.activations, [])
        self.assertEqual(harness.win32.foreground_requests, [])

    def test_a_failed_press_keeps_its_path_code_once_the_sampler_stops(self) -> None:
        harness, now, events = self.sampling_harness(
            lambda _t: self.PICKER,
            lambda _t: [self.PROMPT],
            ui_timeout=0.2,
            press_failure=OSError("no input desktop"),
        )

        with self.assertRaises(HARNESS_FAILURE) as raised:
            self.save_replace(harness)

        self.assertEqual(
            (raised.exception.code, raised.exception.detail),
            ("NATIVE_OVERWRITE_YES_CLICK_FAILED", "OSError"),
        )
        self.assertEqual(
            events[6:8],
            [
                ("move_cursor", 0.025, 182, 58),
                ("send_inputs", 0.025,
                 [native_win32.MOUSEEVENTF_LEFTDOWN, native_win32.MOUSEEVENTF_LEFTUP]),
            ],
        )
        self.assertAlmostEqual(now["value"] - now["origin"], 0.2, places=3)

    def test_the_pickers_own_escape_is_issued_on_the_worker(self) -> None:
        main = self.MAIN
        harness, _now, events = self.sampling_harness(
            lambda t: main if t >= 0.1 else self.PICKER,
            lambda t: [] if t >= 0.1 else [self.PROMPT],
        )
        harness.common_file_dialog = lambda _app: self.PICKER

        returned_ms = harness.select_existing_save_path(
            self.app(), Path("replace.md"), replace=False
        )

        self.assertAlmostEqual(returned_ms, 75.0, places=6)
        self.assertEqual(
            [event[0] for event in events if event[0] in {"click_input:no", "key"}],
            ["click_input:no", "key"],
        )
        self.assertEqual(events[0], ("click_input:no", 0.0))
        self.assertEqual(
            events[1:5],
            [("dialogs", 0.0), ("foreground", 0.0), ("dialogs", 0.0), ("foreground", 0.0)],
        )
        self.assertEqual(events[5], ("key", 0.025))



if __name__ == "__main__":
    unittest.main()
