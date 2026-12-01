"""Unit tests for the Goal 03 native harness without launching a UI."""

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

from scripts.markturbo_tools.native import goal03 as HARNESS, selectors, win32 as native_win32
from scripts.markturbo_tools.native import app as native_app, runtime, win32 as native_win32

from ._native_support import (
    fingerprint,
    goal03_complete as complete,
    goal03_evidence as valid_evidence,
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




class EvidenceSchemaTests(unittest.TestCase):
    def test_accepts_complete_hash_bound_evidence(self) -> None:
        evidence = valid_evidence()

        VALIDATE_EVIDENCE(evidence)

        self.assertEqual(evidence["status"], "PASS")
        self.assertEqual([case["id"] for case in evidence["cases"]], list(REQUIRED_CASE_IDS))

    def test_accepts_a_failed_case_with_its_phase_code(self) -> None:
        evidence = valid_evidence()
        evidence["cases"][0].update(
            status="FAIL",
            reason_code="OVERWRITE_NO_NATIVE_OVERWRITE_DIALOG_TIMEOUT",
            failure_type="HarnessFailure",
            observations={},
        )
        complete(evidence, "FAIL")

        VALIDATE_EVIDENCE(evidence)

    def test_pass_requires_every_phase_fact(self) -> None:
        changed = fingerprint(b"changed")
        for key, value, message in (
            ("welcome_recent_rows", 1, "clean profile"),
            ("overwrite_no_destination_after", changed, "overwrite cancellation"),
            ("overwrite_yes_destination", changed, "confirmed overwrite"),
            ("subsequent_save_destination", changed, "typed text to the new path"),
            ("saved_close_recent_rows", 2, "one recent target"),
            ("saved_close_recent_rows", 0, "one recent target"),
            ("paste_editor", changed, "exact clipboard text"),
            ("paste_clipboard", changed, "CJK and emoji paste text"),
            ("sample_home_rows", 0, "sample file inventory"),
            ("sample_version", "b" * 24, "sample version does not match"),
            ("reopen_editor", changed, "direct reopen"),
            ("recents_open_tabs", 2, "exactly the saved file"),
            ("reopen_recent_count", 11, "exactly ten"),
            ("recents_count_after_restart", 9, "exactly ten"),
            ("recents_rows", 10, "exactly five"),
            ("recents_disabled_rows", 0, "stale recent row"),
            ("recents_rows", True, "invalid recents_rows"),
            ("picker_focus_return_ms", -1.0, "picker_focus_return_ms"),
            ("picker_focus_return_ms", True, "picker_focus_return_ms"),
            ("picker_focus_return_ms", float("nan"), "picker_focus_return_ms"),
            ("process_contexts", [process_context()], "one process context per launch"),
        ):
            with self.subTest(key=key, value=value):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"][key] = value
                with self.assertRaisesRegex(ValueError, message):
                    VALIDATE_EVIDENCE(evidence)

    def test_pass_requires_every_phase_observation(self) -> None:
        for key in sorted(HARNESS.REQUIRED_OBSERVATIONS[CASE_FIRST_USE]):
            with self.subTest(key=key):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"].pop(key)
                with self.assertRaisesRegex(ValueError, "passed case evidence is incomplete"):
                    VALIDATE_EVIDENCE(evidence)


class ParserAndIsolationTests(unittest.TestCase):
    def test_recent_settings_seed_is_valid_input_without_document_content(self) -> None:
        documents = [Path(f"C:/work/recent-{index:02}.md") for index in range(11)]
        text = HARNESS.recent_settings_document(documents).decode("utf-8")
        parsed = tomllib.loads(text)

        self.assertTrue(parsed["show-welcome-on-startup"])
        self.assertEqual(len(parsed["recent-targets"]), 11)
        self.assertEqual(parsed["recent-targets"][1]["display-name"], "recent-01.md")
        self.assertNotIn(DOCUMENT_SENTINEL, text)

    def test_seeded_history_holds_eleven_targets_with_one_missing(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            config = Path(temporary) / "config"
            workspace = Path(temporary) / "workspace"
            documents = HARNESS.seed_recent_history(config, workspace)

            self.assertEqual(HARNESS.persisted_recent_count(config), 11)
            self.assertEqual(
                [path.exists() for path in documents],
                [index != HARNESS.STALE_SEED_INDEX for index in range(11)],
            )
            self.assertTrue(all(workspace.resolve() in path.parents for path in documents))

    def test_unicode_text_clipboard_allows_additional_application_formats(self) -> None:
        self.assertTrue(HAS_UNICODE_CLIPBOARD_TEXT({13, 49161, 49282}))
        self.assertFalse(HAS_UNICODE_CLIPBOARD_TEXT({49161, 49282}))

    def test_materialized_sample_inventory_requires_a_nonempty_self_consistent_tree(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            template = root / "template"
            template.mkdir()
            (template / "README.md").write_bytes(b"sample\n")
            expected_content_hash = hashlib.sha256(b"README.md\0sample\n\0").hexdigest()
            data = root / "data"
            materialized = data / "sample" / expected_content_hash[:24]
            materialized.parent.mkdir(parents=True)
            shutil.copytree(template, materialized)

            evidence = HARNESS.materialized_sample_inventory(data)

            self.assertEqual(
                set(evidence),
                {"sample_file_count", "sample_manifest", "sample_content", "sample_version"},
            )
            self.assertNotIn("README.md", json.dumps(evidence))
            self.assertEqual(evidence["sample_content"]["sha256"], expected_content_hash)
            self.assertEqual(evidence["sample_version"], expected_content_hash[:24])
            (data / "sample" / ("a" * 24)).mkdir()
            with self.assertRaises(HARNESS_FAILURE) as raised:
                HARNESS.materialized_sample_inventory(data)
            self.assertEqual(raised.exception.code, "SAMPLE_MATERIALIZATION_INCOMPLETE")
            shutil.rmtree(data / "sample" / ("a" * 24))
            (materialized / "README.md").unlink()
            with self.assertRaises(HARNESS_FAILURE) as raised:
                HARNESS.materialized_sample_inventory(data)
            self.assertEqual(raised.exception.code, "SAMPLE_MATERIALIZATION_INCOMPLETE")

    def test_sample_version_orders_paths_by_their_bytes_like_the_app(self) -> None:
        # The app names the materialized sample after its files sorted by
        # their UTF-8 path bytes ("B.md" before "a.md"); Windows path order
        # ignores case and would put "a.md" first.
        with tempfile.TemporaryDirectory() as temporary:
            data = Path(temporary) / "data"
            digest = hashlib.sha256(b"B.md\0b\n\0a.md\0a\n\0").hexdigest()
            materialized = data / "sample" / digest[:24]
            materialized.mkdir(parents=True)
            (materialized / "a.md").write_bytes(b"a\n")
            (materialized / "B.md").write_bytes(b"b\n")

            evidence = HARNESS.materialized_sample_inventory(data)

            self.assertEqual(evidence["sample_version"], digest[:24])

    def test_welcome_actions_are_found_by_their_own_automation_ids(self) -> None:
        # The nsh welcome's actions are Buttons that carry their test ids, so
        # an anonymous by-name lookup would never see them.
        harness = mock.Mock()
        app = object()
        GOAL_03_HARNESS.welcome_action(harness, app, HARNESS.WELCOME_SAMPLE_AUTOMATION_ID)
        harness.find_control.assert_called_once_with(
            app,
            "welcome-open-sample",
            "Button",
            "WELCOME_UIA_TIMEOUT",
            "WELCOME_UIA_CONTRACT_MISMATCH",
        )
        harness.find_named.assert_not_called()

    def test_save_as_shortcut_requires_editor_focus_and_sends_six_key_events(self) -> None:
        events = []

        class FakeWin32:
            def require_foreground(self, hwnd, timeout):
                events.append(("foreground", hwnd, timeout))

            def send_inputs(self, inputs):
                events.append(("inputs", len(inputs)))

        class FakeHarness:
            ui_timeout = 3.0
            win32 = FakeWin32()

            def require_source_editor_focus(self, app, failure_code):
                events.append(("focus", app.hwnd, failure_code))

        app = type("App", (), {"hwnd": 42})()
        GOAL_03_HARNESS.request_save_as_shortcut(FakeHarness(), app)

        self.assertEqual(events[0], ("focus", 42, "SAVE_AS_SHORTCUT_EDITOR_NOT_FOCUSED"))
        self.assertEqual(events[1], ("foreground", 42, 3.0))
        self.assertEqual(events[2], ("inputs", 6))

    def test_native_run_plan_wires_the_one_case_to_its_scenario(self) -> None:
        harness = object.__new__(GOAL_03_HARNESS)
        plan = HARNESS.native_run_plan()

        scenarios = plan.scenarios(harness)

        self.assertEqual(plan.required_case_ids, (CASE_FIRST_USE,))
        self.assertEqual(
            tuple(scenario.__func__ for scenario in scenarios),
            (GOAL_03_HARNESS.scenario_first_use,),
        )
        self.assertIs(scenarios[0].__self__, harness)

    def test_constructs_isolated_no_argument_and_explicit_launches(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            exe = root / "bin" / "markturbo.exe"
            data = root / "data"
            config = root / "config"
            workspace = root / "workspace"
            stderr = root / "stderr.log"
            env = {"PATH": "path", "OPENAI_API_KEY": "secret", "ANTHROPIC_API_KEY": "secret"}
            no_argument = BUILD_LAUNCH_SPEC(exe, None, data, config, workspace, stderr, env)
            explicit = BUILD_LAUNCH_SPEC(exe, workspace / "document.md", data, config, workspace, stderr, env)

        self.assertEqual(no_argument.args, (str(exe),))
        self.assertEqual(explicit.args, (str(exe), str(workspace / "document.md")))
        self.assertEqual(no_argument.env["MARKTURBO_DATA_DIR"], str(data))
        self.assertEqual(no_argument.env["MARKTURBO_CONFIG_DIR"], str(config))
        self.assertNotIn("OPENAI_API_KEY", no_argument.env)
        self.assertNotIn("ANTHROPIC_API_KEY", no_argument.env)

    def test_rejects_relative_isolation_paths(self) -> None:
        with self.assertRaisesRegex(ValueError, "launch paths must be absolute"):
            BUILD_LAUNCH_SPEC(Path("markturbo.exe"), None, Path("data"), Path("config"), Path("workspace"), Path("stderr.log"))


def fake_session_harness() -> mock.Mock:
    """A harness whose UI primitives are mocks over a tiny editor/clipboard
    model; the phase methods are real. Saves write real files."""
    harness = mock.Mock()
    for name in ("first_session", "cold_reopen", "restart_recents"):
        setattr(harness, name, getattr(GOAL_03_HARNESS, name).__get__(harness))
    state = {"editor": HARNESS.RESAVE_TEXT, "clipboard": None}
    harness.state = state

    def replace_editor(_app, value):
        state["editor"] = value
        return HARNESS.fingerprint_text(value)

    def wait_file(path, expected, code):
        # The fake product saves the editor's text when the harness waits.
        runtime.write_durable(path, state["editor"].encode("utf-8"))
        actual = runtime.sha256_file(path)
        if actual != expected:
            raise HARNESS_FAILURE(code)
        return actual

    def welcome_action(_app, automation_id):
        return automation_id

    def click_control(control, _code):
        if control == HARNESS.WELCOME_PASTE_AUTOMATION_ID:
            state["editor"] = state["clipboard"]

    harness.replace_editor.side_effect = replace_editor
    harness.wait_file.side_effect = wait_file
    harness.welcome_action.side_effect = welcome_action
    harness.click_control.side_effect = click_control
    harness.editor_fingerprint.side_effect = lambda _app: HARNESS.fingerprint_text(
        state["editor"]
    )
    harness.write_text_clipboard.side_effect = lambda value: state.update(clipboard=value)
    harness.read_text_clipboard.side_effect = lambda: state["clipboard"]
    saved_row = mock.Mock()
    saved_row.element_info.name = "File replace.md"
    harness.wait_recent_controls.return_value = [saved_row]
    harness.welcome_entry_points.return_value = 0
    harness.wait_workspace_home.return_value = [mock.Mock()]
    harness.welcome_absent.return_value = True
    harness.open_tab_count.return_value = 1
    harness.select_existing_save_path.return_value = 1.5
    return harness


class FirstUseScenarioTests(unittest.TestCase):
    def test_three_launches_cover_every_required_observation(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary).resolve()
            harness = fake_session_harness()
            harness.case_roots.return_value = tuple(
                root / "case" / name for name in ("data", "config", "workspace", "stderr.log")
            )
            for path in harness.case_roots.return_value[:3]:
                path.mkdir(parents=True)
            config = root / "case" / "config"
            launches = []

            def launch(target, *_roots):
                settings = config / "settings.toml"
                seeded = (
                    len(tomllib.loads(settings.read_text(encoding="utf-8"))["recent-targets"])
                    if settings.exists()
                    else None
                )
                launches.append((target, seeded))
                if target is not None:
                    # The argv reopen shows the saved file.
                    harness.state["editor"] = HARNESS.RESAVE_TEXT
                return mock.Mock()

            harness.launch_app.side_effect = launch
            stale_row = mock.Mock()
            stale_row.element_info.name = "File recent-01.md — Missing"
            stale_row.is_enabled.return_value = False
            saved_row = RestartRecentsTests.row("File replace.md")
            harness.wait_recent_controls.side_effect = [
                [saved_row],
                [saved_row, *(RestartRecentsTests.row(name) for name in (
                    "Workspace workspace", "File recent-00.md")), stale_row,
                 RestartRecentsTests.row("File recent-02.md")],
            ]
            with (
                mock.patch.object(HARNESS, "persisted_recent_count", return_value=10),
                mock.patch.object(
                    HARNESS, "materialized_sample_inventory", return_value=sample_observation()
                ),
                mock.patch.object(HARNESS, "scan_case_artifacts", return_value={}),
            ):
                observations = GOAL_03_HARNESS.scenario_first_use(harness)

        saved = (root / "case" / "workspace" / "replace.md").resolve()
        # A clean profile first; the seeded eleven before the argv reopen of
        # the overwritten file, and nothing rewritten before the restart.
        self.assertEqual(launches, [(None, None), (saved, 11), (None, 11)])
        self.assertEqual(harness.reap.call_count, HARNESS.LAUNCH_COUNT)
        required = HARNESS.REQUIRED_OBSERVATIONS[CASE_FIRST_USE] | {"flow", "runtime_scan"}
        self.assertEqual(required - set(observations), set())
        # The fake run's own observations satisfy the PASS contract (bar the
        # fakes' process contexts and scan).
        observations.update(process_contexts=[process_context()] * HARNESS.LAUNCH_COUNT)
        observations.pop("runtime_scan")
        checked = valid_evidence()
        checked["cases"][0]["observations"].update(observations)
        VALIDATE_EVIDENCE(checked)

    def test_the_first_session_runs_the_phases_in_order(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            workspace = Path(temporary)
            harness = fake_session_harness()
            with mock.patch.object(
                HARNESS, "materialized_sample_inventory", return_value=sample_observation()
            ):
                observed = harness.first_session(mock.Mock(), workspace, workspace)
            replaced = workspace / "replace.md"
            self.assertEqual(replaced.read_text(encoding="utf-8"), HARNESS.RESAVE_TEXT)
        self.assertEqual(observed["paste_editor"], observed["paste_clipboard"])
        self.assertEqual(observed["overwrite_yes_destination"], observed["paste_editor"])
        self.assertEqual(observed["saved_close_recent_rows"], 1)
        self.assertEqual(observed["picker_focus_return_ms"], 1.5)
        steps = [
            (call[0], call[1][1:] if call[0] == "select_existing_save_path" else ())
            for call in harness.mock_calls
            if call[0] in {
                "welcome_entry_points", "click_control", "select_existing_save_path",
                "wait_title_file", "replace_editor", "save_via_menu", "close_tab_by_keyboard",
            }
        ]
        self.assertEqual(
            [name for name, _ in steps],
            [
                "welcome_entry_points",
                "click_control",  # Paste
                "select_existing_save_path",  # No, then the picker's Escape
                "select_existing_save_path",  # Yes
                "wait_title_file",
                "replace_editor",
                "save_via_menu",
                "close_tab_by_keyboard",
                "click_control",  # Open sample
            ],
        )
        self.assertEqual(
            [call.kwargs for call in harness.select_existing_save_path.call_args_list],
            [{"replace": False}, {"replace": True}],
        )
        harness.wait_title_file.assert_called_once_with(mock.ANY, "replace.md")
        harness.replace_editor.assert_called_once_with(mock.ANY, HARNESS.RESAVE_TEXT)
        harness.click_lifecycle_decision.assert_not_called()

    def test_each_behaviour_failure_names_its_phase(self) -> None:
        """A regression fails inside its phase with its own code, before any
        evidence validation runs."""

        def tamper(name: str, data: bytes):
            def write(*_args, **_kwargs):
                runtime.write_durable(workspace / name, data)

            return write

        def other_row_first(harness):
            row = mock.Mock()
            row.element_info.name = "File other.md"
            harness.wait_recent_controls.return_value = [row]

        def two_rows(harness):
            harness.wait_recent_controls.return_value = (
                harness.wait_recent_controls.return_value + [mock.Mock()]
            )

        def paste_other_text(harness):
            harness.click_control.side_effect = lambda *_: harness.state.update(editor="other")

        def overwrite_kept_other_text(harness):
            # Cancelling changed the buffer: Yes then writes the wrong bytes.
            def pick(*_args: Any, replace: bool) -> float:
                if not replace:
                    harness.state.update(editor="other")
                return 420.0

            harness.select_existing_save_path.side_effect = pick

        def save_dropped_the_edit(harness):
            harness.replace_editor.side_effect = lambda _app, value: HARNESS.fingerprint_text(value)

        cases = (
            ("WELCOME_PROFILE_NOT_CLEAN",
             lambda h: setattr(h.welcome_entry_points, "return_value", 1)),
            ("WELCOME_UIA_TIMEOUT",
             lambda h: setattr(h.welcome_entry_points, "side_effect",
                               HARNESS_FAILURE("WELCOME_UIA_TIMEOUT"))),
            ("PASTE_EXACT_TEXT_MISMATCH", paste_other_text),
            ("OVERWRITE_NO_CHANGED_STATE",
             lambda h: setattr(h.select_existing_save_path, "side_effect", tamper("replace.md", b"x"))),
            ("OVERWRITE_NO_FOCUS_NOT_RESTORED",
             lambda h: setattr(h.require_source_editor_focus, "side_effect",
                               HARNESS_FAILURE("FOCUS_NOT_RESTORED"))),
            ("OVERWRITE_NO_PICKER_FOCUS_NOT_RETURNED",
             lambda h: setattr(h.select_existing_save_path, "side_effect",
                               HARNESS_FAILURE("PICKER_FOCUS_NOT_RETURNED"))),
            ("OVERWRITE_NO_NATIVE_OVERWRITE_DIALOG_TIMEOUT",
             lambda h: setattr(h.select_existing_save_path, "side_effect",
                               HARNESS_FAILURE("NATIVE_OVERWRITE_DIALOG_TIMEOUT"))),
            ("OVERWRITE_YES_DESTINATION_TIMEOUT", overwrite_kept_other_text),
            ("OVERWRITE_YES_TITLE_FILE_TIMEOUT",
             lambda h: setattr(h.wait_title_file, "side_effect",
                               HARNESS_FAILURE("TITLE_FILE_TIMEOUT"))),
            ("SUBSEQUENT_SAVE_DESTINATION_TIMEOUT", save_dropped_the_edit),
            ("SAVED_CLOSE_RECENT_NOT_NEW_PATH", other_row_first),
            ("SAVED_CLOSE_RECENT_COUNT", two_rows),
        )
        for code, arrange in cases:
            with self.subTest(code=code), tempfile.TemporaryDirectory() as temporary:
                workspace = Path(temporary)
                harness = fake_session_harness()
                arrange(harness)
                with (
                    mock.patch.object(
                        HARNESS, "materialized_sample_inventory", return_value=sample_observation()
                    ),
                    self.assertRaises(HARNESS_FAILURE) as raised,
                ):
                    harness.first_session(mock.Mock(), workspace, workspace)
                self.assertEqual(raised.exception.code, code)

    def test_a_clipboard_that_does_not_hold_the_paste_text_blocks(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            workspace = Path(temporary)
            harness = fake_session_harness()
            harness.read_text_clipboard.side_effect = lambda: "other"
            with self.assertRaises(runtime.HarnessBlocked) as raised:
                harness.first_session(mock.Mock(), workspace, workspace)
        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_MISMATCH")

    def test_each_cold_reopen_failure_names_its_phase(self) -> None:
        saved = HARNESS.fingerprint_text(HARNESS.RESAVE_TEXT)
        for code, attribute, value, count in (
            ("REOPEN_EXACT_TEXT_MISMATCH", "editor_fingerprint",
             HARNESS.fingerprint_text("other"), 10),
            ("REOPEN_WELCOME_SHOWN", "welcome_absent", False, 10),
            ("REOPEN_RECENT_BOUND_NOT_TEN", None, None, 11),
        ):
            with self.subTest(code=code):
                harness = fake_session_harness()
                if attribute:
                    getattr(harness, attribute).side_effect = None
                    getattr(harness, attribute).return_value = value
                with (
                    mock.patch.object(HARNESS, "persisted_recent_count", return_value=count),
                    self.assertRaises(HARNESS_FAILURE) as raised,
                ):
                    harness.cold_reopen(mock.Mock(), Path("config"), saved)
                self.assertEqual(raised.exception.code, code)


class ColdReopenClipboardTests(unittest.TestCase):
    def test_the_saved_text_left_on_the_clipboard_is_forgotten_before_the_read(self) -> None:
        harness = fake_session_harness()
        saved = HARNESS.fingerprint_text(HARNESS.RESAVE_TEXT)

        with mock.patch.object(
            HARNESS, "persisted_recent_count", return_value=HARNESS.RECENT_TARGET_BOUND
        ):
            harness.cold_reopen(mock.Mock(), Path("config"), saved)

        reads = [
            name for name, *_ in harness.mock_calls
            if name in {"forget_clipboard_text", "editor_fingerprint"}
        ]
        self.assertEqual(reads, ["forget_clipboard_text", "editor_fingerprint"])
        harness.forget_clipboard_text.assert_called_once_with(saved)


class RecentControlBehaviorTests(unittest.TestCase):
    @staticmethod
    def harness(elements: list[object], query_error: BaseException | None = None) -> object:
        class ElementArray:
            def __init__(self, values: list[object]) -> None:
                self.values = values
                self.Length = len(values)

            def GetElement(self, index: int) -> object:
                return self.values[index]

        class RootElement:
            def FindAll(self, _scope: object, _condition: object) -> ElementArray:
                if query_error is not None:
                    raise query_error
                return ElementArray(elements)

        class FakeIUIA:
            @staticmethod
            def CreatePropertyCondition(property_id: object, value: object) -> object:
                return (property_id, value)

        class FakeUIA:
            UIA_dll = type(
                "UIADll",
                (),
                {
                    "UIA_AutomationIdPropertyId": "automation-id",
                    "UIA_ControlTypePropertyId": "control-type",
                },
            )()
            iuia = FakeIUIA()
            tree_scope = {"descendants": object()}
            known_control_types = {"Button": 1}

        class ElementInfo:
            def __init__(self, element: object) -> None:
                self.automation_id = element.CurrentAutomationId
                self.control_type = "Button" if element.CurrentControlType == 1 else "Text"
                self.visible = element.visible
                self.enabled = element.enabled

        class Control:
            def __init__(self, element_info: ElementInfo) -> None:
                self.element_info = element_info

            def is_visible(self) -> bool:
                return self.element_info.visible

            def is_enabled(self) -> bool:
                return self.element_info.enabled

        harness = object.__new__(HARNESS.Goal03Harness)
        harness.ui_timeout = 0.1
        harness.iuia_class = FakeUIA
        harness.fresh_uia_root = lambda _hwnd: type(
            "Root", (), {"element": RootElement()}
        )()
        harness.uia_wrapper_class = Control
        harness.uia_element_info_class = ElementInfo
        return harness

    @staticmethod
    def element(
        automation_id: str, control_type: int, *, visible: bool = True, enabled: bool = True
    ) -> object:
        return type(
            "Element",
            (),
            {
                "CurrentAutomationId": automation_id,
                "CurrentControlType": control_type,
                "visible": visible,
                "enabled": enabled,
            },
        )()

    def welcome(self, *, recent_rows: int = 0, **overrides: dict) -> list[object]:
        """The welcome's Buttons: each action once (or as `overrides` says),
        `recent_rows` recent rows and an unrelated title-row Button."""
        elements = [self.element("title-settings", 1)]
        for automation_id in HARNESS.WELCOME_ACTION_AUTOMATION_IDS:
            options = overrides.get(automation_id, {})
            elements.extend(
                self.element(
                    automation_id,
                    1,
                    visible=options.get("visible", True),
                    enabled=options.get("enabled", True),
                )
                for _ in range(options.get("count", 1))
            )
        elements.extend(
            self.element(HARNESS.WELCOME_RECENT_AUTOMATION_ID, 1) for _ in range(recent_rows)
        )
        return elements

    def test_welcome_requires_each_action_as_one_enabled_button_in_one_query(self) -> None:
        app = type("App", (), {"hwnd": 42})()
        self.assertEqual(self.harness(self.welcome()).welcome_entry_points(app), 0)
        self.assertEqual(self.harness(self.welcome(recent_rows=2)).welcome_entry_points(app), 2)

        new = HARNESS.WELCOME_NEW_AUTOMATION_ID
        for overrides, code in (
            ({new: {"enabled": False}}, "WELCOME_UIA_TIMEOUT"),
            ({new: {"count": 0}}, "WELCOME_UIA_TIMEOUT"),
            ({new: {"visible": False}}, "WELCOME_UIA_TIMEOUT"),
            ({new: {"count": 2}}, "WELCOME_UIA_CONTRACT_MISMATCH"),
        ):
            with self.subTest(overrides=overrides), self.assertRaises(HARNESS_FAILURE) as raised:
                self.harness(self.welcome(**overrides)).welcome_entry_points(app)
            self.assertEqual(raised.exception.code, code)

    def test_welcome_query_failures_keep_their_type(self) -> None:
        with self.assertRaises(HARNESS_FAILURE) as raised:
            self.harness([], RuntimeError("gone")).welcome_buttons(type("App", (), {"hwnd": 42})())
        self.assertEqual(
            (raised.exception.code, raised.exception.detail),
            ("WELCOME_UIA_QUERY_FAILED", "RuntimeError"),
        )

    def test_open_tabs_are_counted_by_their_mounted_sidebar_close_buttons(self) -> None:
        app = type("App", (), {"hwnd": 42})()
        rows: list[object] = []
        harness = self.harness(rows)

        def open_sidebar(_app: object) -> None:
            rows.extend(
                self.element(selectors.TAB_CLOSE_AUTOMATION_ID, 1, visible=visible)
                for visible in (False, True)
            )

        harness.ensure_sidebar_open = mock.Mock(side_effect=open_sidebar)

        self.assertEqual(harness.open_tab_count(app), 2)
        harness.ensure_sidebar_open.assert_called_once_with(app)

    def test_the_title_file_wait_needs_the_context_labeled_name(self) -> None:
        app = type("App", (), {"hwnd": 42})()
        label = HARNESS.TITLE_FILE_NAME_LABEL.format(name="replace.md")
        served = ["Untitled", "replace.md", label]
        polls: list[str] = []

        def control_by_id(hwnd, automation_id, control_type, code):
            self.assertEqual(
                (hwnd, automation_id, control_type, code),
                (42, "title-file", "Button", "TITLE_FILE_UIA_CONTRACT_MISMATCH"),
            )
            control = mock.Mock()
            control.element_info.name = served[min(len(polls), len(served) - 1)]
            polls.append(control.element_info.name)
            return control

        harness = self.harness([])
        harness.control_by_id = control_by_id
        harness.wait_title_file(app, "replace.md")
        self.assertEqual(polls, ["Untitled", "replace.md", label])
        polls.clear()
        with self.assertRaises(HARNESS_FAILURE) as raised:
            harness.wait_title_file(app, "other.md")
        self.assertEqual(raised.exception.code, "TITLE_FILE_TIMEOUT")

    def test_title_file_label_matches_the_titlebar_source(self) -> None:
        ui = Path(__file__).resolve().parents[2] / "crates" / "mt-app" / "src" / "ui"
        source = (ui / "titlebar.rs").read_text(encoding="utf-8")
        self.assertIn(f'"{HARNESS.TITLE_FILE_NAME_LABEL}"', source)

    def test_recent_query_returns_every_recent_row_button(self) -> None:
        elements = [
            self.element(HARNESS.WELCOME_RECENT_AUTOMATION_ID, 1),
            self.element(HARNESS.WELCOME_RECENT_AUTOMATION_ID, 1),
        ]
        harness = self.harness(elements)

        controls = harness.recent_controls(type("App", (), {"hwnd": 42})())

        self.assertEqual(
            [control.element_info.automation_id for control in controls],
            [HARNESS.WELCOME_RECENT_AUTOMATION_ID] * 2,
        )

    def test_recent_query_rejects_a_hidden_or_mistyped_row(self) -> None:
        for element in (
            self.element(HARNESS.WELCOME_RECENT_AUTOMATION_ID, 2),
            self.element(HARNESS.WELCOME_RECENT_AUTOMATION_ID, 1, visible=False),
        ):
            with self.subTest(element=element), self.assertRaises(HARNESS_FAILURE) as raised:
                self.harness([element]).recent_controls(type("App", (), {"hwnd": 42})())
            self.assertEqual(raised.exception.code, "RECENT_UIA_CONTRACT_MISMATCH")

    def test_workspace_home_rows_share_their_own_id_and_failure_codes(self) -> None:
        harness = self.harness([self.element(HARNESS.WORKSPACE_HOME_FILE_AUTOMATION_ID, 1)])
        controls = harness.workspace_home_files(type("App", (), {"hwnd": 42})())
        self.assertEqual(len(controls), 1)

        harness = self.harness([self.element(HARNESS.WORKSPACE_HOME_FILE_AUTOMATION_ID, 2)])
        with self.assertRaises(HARNESS_FAILURE) as raised:
            harness.workspace_home_files(type("App", (), {"hwnd": 42})())
        self.assertEqual(raised.exception.code, "WORKSPACE_HOME_UIA_CONTRACT_MISMATCH")

    def test_recent_query_preserves_uia_contract_failures(self) -> None:
        failure = HARNESS_FAILURE("RECENT_UIA_CONTRACT_MISMATCH")
        harness = self.harness([], failure)

        with self.assertRaises(HARNESS_FAILURE) as raised:
            harness.recent_controls(type("App", (), {"hwnd": 42})())

        self.assertIs(raised.exception, failure)


class SaveAsPickerTests(unittest.TestCase):
    """The picker is the process's visible task dialog whose filename combo
    holds one ready Edit; nsh 0.7.2 owns it by the hidden surface window, so
    an owner-of-main-window lookup would never see it. The picker's nested
    overwrite confirmation is the task dialog the picker itself owns."""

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


class RestartRecentsTests(unittest.TestCase):
    """The restart phase: five rows, the stale one disabled and named
    `File <name> — Missing`; a real press on it, then a click on the saved
    row, leaves exactly the saved file open."""

    @staticmethod
    def row(name: str, *, enabled: bool = True) -> mock.Mock:
        control = mock.Mock()
        control.element_info.name = name
        control.is_enabled.return_value = enabled
        return control

    def run_phase(
        self, stale: mock.Mock, arrange=lambda harness, rows: None, count: int = 10
    ) -> tuple[mock.Mock, dict, mock.Mock]:
        harness = fake_session_harness()
        saved_row = self.row("File replace.md")
        rows = [saved_row, self.row("Workspace workspace"), self.row("File recent-00.md"), stale,
                self.row("File recent-02.md")]
        harness.wait_recent_controls.return_value = rows
        arrange(harness, rows)
        with mock.patch.object(HARNESS, "persisted_recent_count", return_value=count):
            observed = harness.restart_recents(
                mock.Mock(), Path("config"), Path("recent-01.md"), Path("replace.md")
            )
        return harness, observed, saved_row

    def test_the_saved_row_fences_the_stale_press_before_the_tabs_are_counted(self) -> None:
        stale = self.row("File recent-01.md — Missing", enabled=False)
        harness, observed, saved_row = self.run_phase(stale)
        fence = [
            call
            for call in harness.mock_calls
            if call[0] in {
                "hold_control", "click_control", "wait_title_file", "sleep", "open_tab_count",
                "close_app",
            }
        ]
        self.assertEqual(
            fence,
            [
                mock.call.hold_control(
                    mock.ANY, stale, HARNESS.STALE_RECENT_PRESS_SECONDS, "STALE_PRESS_FAILED"
                ),
                mock.call.click_control(saved_row, "SAVED_ROW_CLICK_FAILED"),
                mock.call.wait_title_file(mock.ANY, "replace.md"),
                mock.call.sleep(HARNESS.OPEN_TABS_SETTLE_SECONDS),
                mock.call.open_tab_count(mock.ANY),
                mock.call.close_app(mock.ANY),
            ],
        )
        # No clipboard read: the title row and the tab count prove the reopen.
        harness.editor_fingerprint.assert_not_called()
        self.assertEqual(
            {key: observed[key] for key in (
                "recents_rows", "recents_disabled_rows", "recents_open_tabs",
                "recents_count_after_restart")},
            {"recents_rows": 5, "recents_disabled_rows": 1, "recents_open_tabs": 1,
             "recents_count_after_restart": 10},
        )

    def test_an_enabled_or_unmarked_stale_row_fails(self) -> None:
        for stale in (
            self.row("File recent-01.md — Missing", enabled=True),
            self.row("File recent-01.md", enabled=False),
        ):
            with self.subTest(name=stale.element_info.name), self.assertRaises(
                HARNESS_FAILURE
            ) as raised:
                self.run_phase(stale)
            self.assertEqual(raised.exception.code, "RECENTS_STALE_NOT_DEGRADED")

    def test_each_restart_failure_names_its_phase(self) -> None:
        stale = self.row("File recent-01.md — Missing", enabled=False)

        for code, arrange, count in (
            ("RECENTS_ROW_COUNT", lambda _h, rows: rows.append(self.row("File more.md")), 10),
            ("RECENTS_DISABLED_COUNT", lambda _h, rows: rows[2].is_enabled.configure_mock(
                return_value=False), 10),
            ("RECENTS_STALE_UIA_CONTRACT_MISMATCH",
             lambda _h, rows: rows.__setitem__(4, self.row("File recent-01.md copy")), 10),
            # A stale press that opened something, or a mis-hit neighbour.
            ("RECENTS_EXTRA_TAB_OPENED",
             lambda h, _rows: setattr(h.open_tab_count, "return_value", 2), 10),
            ("RECENTS_SAVED_ROW_UIA_CONTRACT_MISMATCH",
             lambda _h, rows: rows.__setitem__(0, self.row("File renamed.md")), 10),
            ("RECENTS_TITLE_FILE_TIMEOUT",
             lambda h, _rows: setattr(h.wait_title_file, "side_effect",
                                      HARNESS_FAILURE("TITLE_FILE_TIMEOUT")), 10),
            ("RECENTS_RECENT_BOUND_NOT_TEN", lambda _h, _rows: None, 11),
        ):
            with self.subTest(code=code), self.assertRaises(HARNESS_FAILURE) as raised:
                self.run_phase(stale, arrange, count)
            self.assertEqual(raised.exception.code, code)


class RuntimeArtifactPrivacyTests(unittest.TestCase):
    def test_runtime_scan_rejects_document_text_in_data_or_config_but_not_workspace(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "data" / "logs").mkdir(parents=True)
            (root / "config").mkdir()
            (root / "workspace").mkdir()
            (root / "data" / "logs" / "markturbo.log").write_text("startup", encoding="utf-8")
            (root / "stderr.log").write_text("", encoding="utf-8")
            (root / "workspace" / "saved.md").write_text(DOCUMENT_SENTINEL, encoding="utf-8")
            HARNESS.scan_case_artifacts(root)

            for leak in ("data/leak.log", "config/settings.toml"):
                with self.subTest(leak=leak):
                    (root / leak).write_text(DOCUMENT_SENTINEL, encoding="utf-8")
                    with self.assertRaises(HARNESS_FAILURE) as raised:
                        HARNESS.scan_case_artifacts(root)
                    self.assertEqual(raised.exception.code, "UTF8_DOCUMENT_SENTINEL_LEAKED")
                    (root / leak).unlink()


if __name__ == "__main__":
    unittest.main()
