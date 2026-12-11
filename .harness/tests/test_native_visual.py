"""Behavioral tests for the Goal 09 capture matrix's portable contract."""

from __future__ import annotations

import shutil

import http.client
import json
import os
import tempfile
import threading
import tomllib
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

from markturbo_tools.native import runtime, visual, win32 as native_win32

from ._native_support import require_no_plaintext_credentials


class MatrixTests(unittest.TestCase):
    def test_default_matrix_has_every_state_language_viewport_and_mode(self) -> None:
        cells = visual.matrix_cells()
        self.assertEqual(len(cells), 132)
        self.assertEqual(cells[0].cell_id, "en-us-clean-profile-welcome-minimum-light")
        self.assertEqual(cells[-1].cell_id, "zh-cn-settings-wide-dark")
        self.assertEqual(
            {cell.state for cell in cells},
            set(visual.STATES),
        )
        self.assertEqual(
            {cell.language for cell in cells},
            set(visual.LANGUAGES),
        )

    def test_goal17_cjk_recipe_is_opt_in_and_separate_from_the_default_matrix(self) -> None:
        cell = visual.cjk_optics_cell()
        self.assertEqual(cell.cell_id, "zh-cn-cjk-optics-default-light")
        self.assertNotIn(cell.state, visual.STATES)
        self.assertEqual(
            visual.CJK_OPTICS_VARIANTS,
            (
                ("cjk-optics-plus-0", "+0"),
                ("cjk-optics-plus-1px", "+1px"),
                ("cjk-optics-plus-1px-next-weight", "+1px / next companion weight"),
            ),
        )
        arguments = visual.parser().parse_args(
            ["--exe", "markturbo.exe", "--out", "captures", "--goal17-cjk-optics"]
        )
        self.assertTrue(arguments.goal17_cjk_optics)

    def test_goal17_capture_seeds_only_the_font_before_app_launch(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            user_data = root / "user-data"
            source = user_data / "fonts" / visual.CJK_COMPANION_FONT_NAME
            source.parent.mkdir(parents=True)
            source.write_bytes(b"companion font")
            (user_data / "settings.toml").write_text("theme = 'dark'", encoding="utf-8")
            harness = mock.Mock()
            observed: dict[str, Any] = {}

            def stop_before_launch(
                _target: Path | None,
                data: Path,
                _config: Path,
                _workspace: Path,
                _stderr: Path,
            ) -> None:
                observed["data_entries"] = sorted(path.name for path in data.iterdir())
                font_dir = data / "fonts"
                observed["font_entries"] = sorted(path.name for path in font_dir.iterdir())
                observed["font_bytes"] = (font_dir / visual.CJK_COMPANION_FONT_NAME).read_bytes()
                raise runtime.HarnessFailure("CJK_TEST_STOP")

            harness.launch_app.side_effect = stop_before_launch
            with (
                mock.patch.object(visual, "VisualHarness", return_value=harness),
                mock.patch.dict(
                    os.environ, {"MARKTURBO_DATA_DIR": str(user_data)}, clear=False
                ),
            ):
                receipt = visual.capture_cell(
                    mock.Mock(),
                    Path("markturbo.exe"),
                    root / "out",
                    visual.cjk_optics_cell(),
                    visual.SourceBinding("head", "tree", False, None),
                    {},
                    (),
                    mock.Mock(),
                )

            self.assertEqual(observed["data_entries"], ["fonts"])
            self.assertEqual(observed["font_entries"], [visual.CJK_COMPANION_FONT_NAME])
            self.assertEqual(observed["font_bytes"], b"companion font")
            self.assertEqual(receipt["reason_code"], "CJK_TEST_STOP")
            harness.cleanup.assert_called_once()

    def test_missing_goal17_companion_font_blocks_capture_before_launch(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            user_data = root / "user-data"
            harness = mock.Mock()
            with (
                mock.patch.object(visual, "VisualHarness", return_value=harness),
                mock.patch.dict(
                    os.environ, {"MARKTURBO_DATA_DIR": str(user_data)}, clear=False
                ),
            ):
                receipt = visual.capture_cell(
                    mock.Mock(),
                    Path("markturbo.exe"),
                    root / "out",
                    visual.cjk_optics_cell(),
                    visual.SourceBinding("head", "tree", False, None),
                    {},
                    (),
                    mock.Mock(),
                )

            harness.launch_app.assert_not_called()
            stored = json.loads(
                (
                    root
                    / "out"
                    / "cells"
                    / visual.cjk_optics_cell().cell_id
                    / "receipt.json"
                ).read_text(encoding="utf-8")
            )
            self.assertEqual(receipt["status"], "BLOCKED")
            self.assertEqual(stored["status"], "BLOCKED")
            self.assertEqual(stored["reason_code"], "CJK_COMPANION_FONT_MISSING")
            self.assertNotIn(str(user_data), json.dumps(stored))

    def test_goal17_capture_requires_the_companion_font_to_be_loaded(self) -> None:
        harness = mock.Mock()
        harness.shows_text.side_effect = lambda _app, text: (
            text == visual.CJK_COMPANION_FONT_LOADED
        )
        visual.require_companion_font_loaded(harness, mock.Mock())

        harness.shows_text.side_effect = lambda _app, text: (
            text == visual.CJK_COMPANION_FONT_UNAVAILABLE
        )
        with self.assertRaises(runtime.HarnessBlocked) as raised:
            visual.require_companion_font_loaded(harness, mock.Mock())
        self.assertEqual(raised.exception.code, "CJK_COMPANION_FONT_NOT_LOADED")

        with mock.patch.object(
            visual,
            "wait_until",
            side_effect=runtime.HarnessFailure("CJK_COMPANION_FONT_STATE_MISSING"),
        ):
            with self.assertRaises(runtime.HarnessBlocked) as missing:
                visual.require_companion_font_loaded(harness, mock.Mock())
        self.assertEqual(missing.exception.code, "CJK_COMPANION_FONT_STATE_MISSING")

    def test_goal17_capture_cell_blocks_when_the_companion_font_is_unavailable(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            user_data = root / "user-data"
            font = user_data / "fonts" / visual.CJK_COMPANION_FONT_NAME
            font.parent.mkdir(parents=True)
            font.write_bytes(b"companion font")
            app = mock.Mock(window=mock.Mock(handle=1))
            harness = object.__new__(visual.VisualHarness)
            harness.ui_timeout = 0.2
            harness.launch_app = mock.Mock(return_value=app)
            harness.reap = mock.Mock()
            harness.cleanup = mock.Mock()
            harness.require = mock.Mock(return_value=object())
            harness.shows_text = lambda _app, text: text != visual.CJK_COMPANION_FONT_LOADED
            window = mock.Mock(hwnd=1)
            window.foreground.return_value = True
            window.accessibility.return_value = {"unnamed": []}
            window.obstruction.return_value = {"visible": False}
            win32 = mock.Mock()
            win32.user32.GetDpiForWindow.return_value = 96

            with (
                mock.patch.object(visual, "VisualHarness", return_value=harness),
                mock.patch.object(visual, "AppWindow", return_value=window),
                mock.patch.object(
                    visual, "dpi_awareness", return_value=(0, 0, (0, 0, 500, 500))
                ),
                mock.patch.object(visual, "capture_window", side_effect=RuntimeError),
                mock.patch.object(visual, "SETTLE_SECONDS", 0),
                mock.patch.dict(
                    os.environ, {"MARKTURBO_DATA_DIR": str(user_data)}, clear=False
                ),
            ):
                receipt = visual.capture_cell(
                    win32,
                    root / "markturbo.exe",
                    root / "out",
                    visual.cjk_optics_cell(),
                    visual.SourceBinding("head", "tree", False, None),
                    {"name": "markturbo.exe", "byte_count": 1, "sha256": "a" * 64},
                    (None,) * 5,
                    None,
                )

        self.assertEqual(
            (receipt["status"], receipt["reason_code"]),
            ("BLOCKED", "CJK_COMPANION_FONT_NOT_LOADED"),
        )

    def test_physical_viewports_convert_dip_to_the_window_dpi(self) -> None:
        self.assertEqual(visual.physical_viewport("minimum", 120), (900, 600))
        self.assertEqual(visual.physical_viewport("default", 120), (1750, 1125))
        self.assertEqual(visual.physical_viewport("wide", 120), (2400, 1350))
        self.assertEqual(visual.physical_viewport("default", 96), (1400, 900))

    def test_credential_identity_is_endpoint_bound(self) -> None:
        first = visual.credential_identity(43123)
        second = visual.credential_identity(43124)
        self.assertNotEqual(first, second)
        self.assertIn("wire=openai-responses", first)
        self.assertIn("host=127.0.0.1", first)
        self.assertRegex(first, r"identity-sha256=[0-9a-f]{64}$")

    def test_theme_check_tells_the_two_rooms_apart(self) -> None:
        light = visual.THEME_BACKGROUNDS["light"]
        dark = visual.THEME_BACKGROUNDS["dark"]
        self.assertEqual(visual.color_distance(light, visual.expected_background("light")), 0)
        self.assertLessEqual(visual.color_distance((16, 18, 20), dark), 10)
        self.assertGreater(visual.color_distance(light, dark), 10)

    def test_settings_write_requested_identity_without_a_credential(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "settings.toml"
            visual.write_settings(path, "dark", "zh-cn", None)
            settings = tomllib.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(settings, {"theme": "dark", "language": "zh-cn"})

            server = visual.ReviewServer(hold=False)
            try:
                visual.write_settings(path, "light", "en-us", server)
            finally:
                server.server.server_close()
            settings = tomllib.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(settings["model-provider"], "openai-responses")
            self.assertEqual(settings["model-base-url"], server.base_url)
            self.assertEqual(
                settings["model-environment-key-identity"],
                visual.credential_identity(server.port),
            )
            require_no_plaintext_credentials(settings)

    def test_the_settings_privacy_check_rejects_a_seeded_legacy_credential(self) -> None:
        settings = tomllib.loads('theme = "dark"\ntranslate-api-key = "synthetic"\n')
        with self.assertRaisesRegex(AssertionError, "translate-api-key"):
            require_no_plaintext_credentials(settings)

    def test_web_preview_rejects_a_blank_pane_and_accepts_content(self) -> None:
        from PIL import Image, ImageDraw

        for ground in ((255, 255, 255), (16, 17, 19)):
            blank = Image.new("RGB", (900, 600), ground)
            self.assertFalse(visual.web_content_present(blank, (270, 250, 890, 550)))
            painted = blank.copy()
            ink = (128, 128, 128)
            ImageDraw.Draw(painted).rectangle((300, 300, 500, 400), fill=ink)
            self.assertTrue(visual.web_content_present(painted, (270, 250, 890, 550)))

    def test_web_preview_accepts_small_text_in_the_wide_pane(self) -> None:
        from PIL import Image, ImageDraw

        wide = Image.new("RGB", (2400, 1350), (255, 255, 255))
        ImageDraw.Draw(wide).rectangle((340, 290, 620, 460), fill=(20, 20, 20))
        self.assertTrue(visual.web_content_present(wide, (325, 271, 2400, 1321)))

    def test_composited_page_lands_on_the_reported_pane_rectangle(self) -> None:
        import io

        from PIL import Image

        background = Image.new("RGB", (300, 200), (255, 255, 255))
        page = Image.new("RGB", (100, 100), (10, 20, 30))
        buffer = io.BytesIO()
        page.save(buffer, format="PNG")
        composed = visual.composite_web(
            background, buffer.getvalue(), (50, 40, 150, 140)
        )
        self.assertEqual(composed.getpixel((60, 50)), (10, 20, 30))
        self.assertEqual(composed.getpixel((10, 10)), (255, 255, 255))

    def test_csv_parser_rejects_unknown_values(self) -> None:
        with self.assertRaises(Exception):
            visual.parse_csv("minimum,enormous", tuple(visual.VIEWPORTS))

    def test_child_environment_is_restored_after_the_launch(self) -> None:
        name = "MARKTURBO_GOAL09_TEST_VARIABLE"
        self.assertNotIn(name, os.environ)
        with visual.child_environment({name: "1"}):
            self.assertEqual(os.environ[name], "1")
        self.assertNotIn(name, os.environ)


def post(
    server: visual.ReviewServer,
    path: str = "/v1/responses",
    payload: dict[str, object] | None = None,
) -> tuple[int, bytes]:
    connection = http.client.HTTPConnection("127.0.0.1", server.port, timeout=5)
    try:
        body = json.dumps(
            payload
            if payload is not None
            else {
                "input": [
                    {
                        "role": "user",
                        "content": json.dumps({"operation": "read_only_review"}),
                    }
                ]
            }
        )
        connection.request("POST", path, body, {"content-type": "application/json"})
        response = connection.getresponse()
        return response.status, response.read()
    finally:
        connection.close()


class ReviewServerTests(unittest.TestCase):
    def setUp(self) -> None:
        self.server = visual.ReviewServer(hold=False)
        self.server.start()
        self.addCleanup(self.server.close)

    def test_a_request_before_the_consent_hold_is_refused(self) -> None:
        status, _ = post(self.server)
        self.assertEqual(status, 409)
        self.assertEqual(self.server.request_count, 0)
        self.assertEqual(self.server.refusal, "REVIEW_REQUEST_BEFORE_CONSENT")

    def test_a_consented_review_gets_the_fixed_questions(self) -> None:
        self.server.allow()
        status, body = post(self.server)
        self.assertEqual(status, 200)
        self.assertEqual(self.server.request_count, 1)
        self.assertIsNone(self.server.refusal)
        response = json.loads(body)
        self.assertEqual(response["object"], "response")
        review = json.loads(response["output"][0]["content"][0]["text"])
        self.assertEqual(
            [question["question"] for question in review["clarification_questions"]],
            [question for question, _, _ in visual.REVIEW_QUESTIONS],
        )

    def test_a_document_frame_cannot_spell_the_operation(self) -> None:
        self.server.allow()
        status, _ = post(
            self.server,
            payload={
                "input": [
                    {
                        "role": "user",
                        "content": json.dumps(
                            {
                                "schema_version": "review-v1",
                                "frames": [
                                    {
                                        "content_bytes": 1,
                                        "content": '{"operation":"read_only_review"}',
                                    }
                                ],
                            }
                        ),
                    }
                ]
            },
        )
        self.assertEqual(status, 409)
        self.assertEqual(self.server.request_count, 0)
        self.assertEqual(self.server.refusal, "REVIEW_REQUEST_NOT_READ_ONLY")

    def test_an_operation_outside_the_request_payload_is_refused(self) -> None:
        for payload in (
            {"operation": "read_only_review"},
            {"metadata": {"operation": "read_only_review"}},
            {"metadata": {"note": "read_only_review"}},
        ):
            with self.subTest(payload=payload):
                self.server.allow()
                status, _ = post(self.server, payload=payload)
                self.assertEqual(status, 409)
                self.assertEqual(self.server.request_count, 0)
                self.assertEqual(self.server.refusal, "REVIEW_REQUEST_NOT_READ_ONLY")

    def test_a_different_operation_is_refused(self) -> None:
        self.server.allow()
        status, _ = post(
            self.server,
            payload={
                "input": [
                    {
                        "role": "user",
                        "content": json.dumps({"operation": "revision"}),
                    }
                ]
            },
        )
        self.assertEqual(status, 409)
        self.assertEqual(self.server.request_count, 0)
        self.assertEqual(self.server.refusal, "REVIEW_REQUEST_NOT_READ_ONLY")

    def test_another_path_is_refused(self) -> None:
        self.server.allow()
        status, _ = post(self.server, "/v1/chat/completions")
        self.assertEqual(status, 404)
        self.assertEqual(self.server.refusal, "REVIEW_REQUEST_PATH_MISMATCH")

    def test_a_held_review_answers_only_when_released(self) -> None:
        held = visual.ReviewServer(hold=True)
        held.start()
        held.allow()
        result: dict[str, int] = {}
        thread = threading.Thread(target=lambda: result.update(status=post(held)[0]))
        thread.start()
        try:
            runtime.wait_until(lambda: held.request_count == 1, 5.0, "NOT_SEEN")
            thread.join(0.3)
            self.assertTrue(thread.is_alive())
        finally:
            held.close()
        thread.join(5)
        self.assertEqual(result.get("status"), 200)


class FakeControl:
    def __init__(self, ui: FakeUi, automation_id: str) -> None:
        self.ui = ui
        self.automation_id = automation_id
        self.element_info = mock.Mock(name=automation_id)
        self.element_info.name = ui.names.get(automation_id, "")

    def is_visible(self) -> bool:
        return True

    def is_enabled(self) -> bool:
        return True

    def invoke(self) -> None:
        self.ui.pressed.append(self.automation_id)
        self.ui.on_press(self.automation_id)


class FakeUi:
    """The controls a fake app shows, keyed by AutomationId, and what each
    press reveals next. `uia_hidden` models the plain containers a UIA walk
    looks through: their test ids never reach the tree."""

    def __init__(
        self,
        shown: set[str],
        reveals: dict[str, set[str]],
        uia_hidden: set[str] | None = None,
    ) -> None:
        self.shown = set(shown)
        self.reveals = reveals
        self.uia_hidden = set(uia_hidden or ())
        self.names: dict[str, str] = {}
        self.texts: set[str] = set()
        self.pressed: list[str] = []
        self.compatibility_on = False

    def on_press(self, automation_id: str) -> None:
        self.shown |= self.reveals.get(automation_id, set())
        if automation_id == "title-view":
            names = (
                "View: Edit — switch to Split",
                "View: Split — switch to Preview",
                "View: Preview — switch to Edit",
            )
            reached = (names.index(self.names[automation_id]) + 1) % len(names)
            self.names[automation_id] = names[reached]
            if reached == 2 and self.compatibility_on:
                self.shown.add("web-view")
            if reached == 1:
                self.texts.add(visual.PLAN_HEADING)
            elif reached == 0:
                self.texts.discard(visual.PLAN_HEADING)


def fake_harness(ui: FakeUi) -> visual.VisualHarness:
    harness = object.__new__(visual.VisualHarness)
    harness.ui_timeout = 0.2
    harness._credential = None

    def control_by_id(_hwnd: int, automation_id: str, control_type: str, *_args: Any) -> Any:
        if automation_id in ui.uia_hidden or automation_id not in ui.shown:
            return None
        if automation_id == "web-view":
            assert control_type == "Group"
        return FakeControl(ui, automation_id)

    def menu_command(_app: Any, automation_id: str) -> None:
        FakeControl(ui, automation_id).invoke()

    def set_compatibility(_app: Any, on: bool) -> None:
        ui.pressed.append("title-menu-web")
        ui.compatibility_on = on

    harness.control_by_id = control_by_id
    harness.menu_command = menu_command
    harness.set_compatibility = set_compatibility
    harness.name_present = lambda _app, name, _type: name in ui.texts
    harness.editor_control = lambda *_args: object()
    return harness


APP = mock.Mock(hwnd=1)


def cell(state: str, language: str = "en-us") -> visual.Cell:
    return visual.Cell(state, language, "default", "light")


class StatePlanTests(unittest.TestCase):
    def test_every_state_has_a_plan(self) -> None:
        harness = fake_harness(FakeUi(set(), {}))
        self.assertEqual(
            set(harness._plans()),
            set(visual.STATES) | {visual.CJK_OPTICS_STATE},
        )

    def test_the_goal17_comparison_is_one_more_plan_entry(self) -> None:
        harness = fake_harness(FakeUi(set(), {}))
        harness.cjk_optics = mock.Mock(return_value={"comparison_view": "goal17-cjk-optics"})
        markers = harness.prepare(APP, visual.cjk_optics_cell(), Path("plan.md"), None)

        harness.cjk_optics.assert_called_once()
        self.assertEqual(markers, {"comparison_view": "goal17-cjk-optics"})

    def test_settings_is_proven_by_its_close_action_not_by_the_menu_press(self) -> None:
        ui = FakeUi(
            {"title-settings", "settings-close"},
            {"title-menu-settings": {"settings-close"}},
            uia_hidden={"settings-page"},
        )
        markers = fake_harness(ui).prepare(APP, cell("settings"), Path("plan.md"), None)
        self.assertEqual(ui.pressed, ["title-menu-settings"])
        self.assertIn("settings-close", markers)

        unopened = FakeUi({"title-settings"}, {})
        with self.assertRaises(runtime.HarnessFailure) as raised:
            fake_harness(unopened).prepare(APP, cell("settings"), Path("plan.md"), None)
        self.assertEqual(raised.exception.code, "SETTINGS_PAGE_MISSING")

    def test_the_fake_uia_tree_hides_a_plain_container_view(self) -> None:
        ui = FakeUi(
            {"settings-page", "settings-close"},
            {},
            uia_hidden={"settings-page"},
        )
        harness = fake_harness(ui)
        self.assertFalse(harness.present(APP, "settings-page"))
        self.assertTrue(harness.present(APP, "settings-close"))

    def test_welcome_fails_when_a_document_is_already_open(self) -> None:
        ui = FakeUi({"welcome-new-file", "title-file"}, {})
        with self.assertRaises(runtime.HarnessFailure) as raised:
            fake_harness(ui).prepare(APP, cell("clean-profile-welcome"), Path("p"), None)
        self.assertEqual(raised.exception.code, "CLEAN_PROFILE_WELCOME_DOCUMENT_OPEN")

    def test_a_document_state_waits_for_the_fixture_tab(self) -> None:
        ui = FakeUi({"title-file", "title-view"}, {})
        ui.names["title-view"] = "View: Edit — switch to Split"
        ui.names["title-file"] = "other.md"
        with self.assertRaises(runtime.HarnessFailure) as raised:
            fake_harness(ui).prepare(APP, cell("web-compatibility-preview"), Path("p"), None)
        self.assertEqual(raised.exception.code, "WEB_COMPATIBILITY_PREVIEW_DOCUMENT_NOT_OPEN")
        self.assertEqual(ui.pressed, [])

        ui.names["title-file"] = visual.PLAN_NAME
        markers = fake_harness(ui).prepare(APP, cell("web-compatibility-preview"), Path("p"), None)
        self.assertEqual(ui.pressed, ["title-menu-web", "title-view", "title-view"])
        self.assertEqual(markers, ["title-file", "title-menu-web", "title-view", "web-view"])

    def test_edit_and_split_proofs_name_the_view_button(self) -> None:
        ui = FakeUi({"title-file", "title-view"}, {})
        ui.names["title-file"] = visual.PLAN_NAME
        ui.names["title-view"] = "View: Preview — switch to Edit"
        ui.texts.add(visual.PLAN_HEADING)
        harness = fake_harness(ui)
        harness.type_at_end = mock.Mock()
        harness.wait_name = mock.Mock(side_effect=lambda _app, name, *_args: self.assertIn(name, ui.texts))

        markers = harness.prepare(APP, cell("ordinary-edit"), Path("p"), None)
        self.assertEqual(markers, ["title-file", "title-view", "editor"])
        self.assertEqual(ui.pressed, ["title-view"])
        self.assertNotIn(visual.PLAN_HEADING, ui.texts)
        harness.type_at_end.assert_called_once_with(APP, visual.ORDINARY_EDIT_TEXT)

        markers = harness.prepare(APP, cell("native-preview-or-split"), Path("p"), None)
        self.assertEqual(markers, ["title-file", "title-view", "editor", "preview"])
        self.assertEqual(ui.pressed, ["title-view", "title-view"])
        harness.wait_name.assert_called_once_with(APP, visual.PLAN_HEADING, "Text", "PREVIEW_MISSING", None)

    def test_review_sends_only_through_the_consent_hold(self) -> None:
        ui = FakeUi(
            {"title-file", "title-review"},
            {"title-review": {"consent-send"}},
        )
        ui.names["title-file"] = visual.PLAN_NAME
        server = visual.ReviewServer(hold=True)
        server.start()
        self.addCleanup(server.close)
        harness = fake_harness(ui)
        holds: list[bool] = []

        def hold(_app: Any, control: Any, _seconds: float, _code: str) -> None:
            # The real hold's effect: the app sends, then shows its wait.
            self.assertEqual(control.automation_id, "consent-send")
            holds.append(server.consented.is_set())
            threading.Thread(target=post, args=(server,), daemon=True).start()
            ui.shown.add("review-cancel")

        harness.hold_control = hold
        markers = harness.prepare(APP, cell("review-loading"), Path("p"), server)
        self.assertEqual(holds, [True])
        self.assertEqual(server.request_count, 1)
        self.assertEqual(ui.pressed, ["title-review"])
        self.assertEqual(markers[-1], "review-cancel")

    def test_context_is_proven_by_its_source_toggle_in_the_cell_language(self) -> None:
        for language in visual.LANGUAGES:
            ui = FakeUi({"title-file"}, {"title-menu-context": {"context-close"}})
            ui.names["title-file"] = visual.PLAN_NAME
            ui.texts.add(visual.CONTEXT_SOURCE_TOGGLE[language])
            markers = fake_harness(ui).prepare(
                APP, cell("effective-agent-context", language), Path("p"), None
            )
            self.assertEqual(markers[-1], "context-source-toggle")

        empty = FakeUi({"title-file"}, {"title-menu-context": {"context-close"}})
        empty.names["title-file"] = visual.PLAN_NAME
        with self.assertRaises(runtime.HarnessFailure) as raised:
            fake_harness(empty).prepare(APP, cell("effective-agent-context"), Path("p"), None)
        self.assertEqual(raised.exception.code, "EFFECTIVE_AGENT_CONTEXT_CONTEXT_SOURCE_MISSING")

    def review_ui(self) -> tuple[FakeUi, visual.ReviewServer]:
        ui = FakeUi({"title-file", "title-review"}, {"title-review": {"consent-send"}})
        ui.names["title-file"] = visual.PLAN_NAME
        server = visual.ReviewServer(hold=True)
        server.start()
        self.addCleanup(server.close)
        return ui, server

    @mock.patch.object(visual, "REQUEST_SENT_TIMEOUT_SECONDS", 0.2)
    def test_an_unseen_hold_is_repeated_once_while_the_card_is_open(self) -> None:
        ui, server = self.review_ui()
        harness = fake_harness(ui)

        def second_hold_sends(_app: Any, _control: Any, _seconds: float, _code: str) -> None:
            if harness.consent_holds == 2:
                threading.Thread(target=post, args=(server,), daemon=True).start()
                ui.shown.add("review-cancel")

        harness.hold_control = second_hold_sends
        harness.prepare(APP, cell("review-loading"), Path("p"), server)
        self.assertEqual(harness.consent_holds, 2)
        self.assertEqual(server.request_count, 1)

        ui, server = self.review_ui()
        harness = fake_harness(ui)
        harness.hold_control = lambda *_args: ui.shown.discard("consent-send")
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.prepare(APP, cell("review-loading"), Path("p"), server)
        self.assertEqual(raised.exception.code, "REVIEW_LOADING_REVIEW_REQUEST_NOT_SENT")
        self.assertEqual(harness.consent_holds, 1)

    def test_a_review_sent_before_the_consent_card_fails(self) -> None:
        ui = FakeUi({"title-file", "title-review"}, {"title-review": {"consent-send"}})
        ui.names["title-file"] = visual.PLAN_NAME
        server = visual.ReviewServer(hold=False)
        server.start()
        self.addCleanup(server.close)
        post(server)
        harness = fake_harness(ui)
        harness.hold_control = mock.Mock()
        with self.assertRaises(runtime.HarnessFailure) as raised:
            harness.prepare(APP, cell("review-loading"), Path("p"), server)
        self.assertEqual(raised.exception.code, "REVIEW_LOADING_REVIEW_REQUEST_BEFORE_CONSENT")
        harness.hold_control.assert_not_called()


class CaptureCellTests(unittest.TestCase):
    def test_a_profile_a_browser_holds_is_removed_after_ending_that_browser(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            profile = Path(temporary) / "profile"
            (profile / "local-app-data").mkdir(parents=True)
            held = {"browser": True}
            real_rmtree = visual.shutil.rmtree

            def rmtree(path: Path, ignore_errors: bool = False) -> None:
                if not held["browser"]:
                    real_rmtree(path, ignore_errors=ignore_errors)

            def stop(path: Path) -> None:
                self.assertEqual(path, profile)
                held["browser"] = False

            with (
                mock.patch.object(visual.shutil, "rmtree", rmtree),
                mock.patch.object(visual, "stop_profile_browsers", side_effect=stop) as stopped,
            ):
                visual.remove_profile(profile, 0.1)
            self.assertFalse(profile.exists())
            stopped.assert_called_once()

    def test_a_profile_that_cannot_be_removed_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            profile = Path(temporary) / "profile"
            (profile / "local-app-data").mkdir(parents=True)
            with (
                mock.patch.object(
                    visual.shutil, "rmtree", lambda _path, ignore_errors=False: None
                ),
                mock.patch.object(visual, "stop_profile_browsers") as stopped,
            ):
                with self.assertRaises(runtime.HarnessFailure) as raised:
                    visual.remove_profile(profile, 0.05)

            self.assertEqual(raised.exception.code, "PROFILE_NOT_REMOVED")
            stopped.assert_called_once()

    def test_a_cleanup_failure_marks_the_cell_failed_with_its_code(self) -> None:
        def launch(_self: Any, _target: Path | None, *_args: Any) -> None:
            raise runtime.HarnessFailure("MAIN_WINDOW_UIA_TIMEOUT")

        with tempfile.TemporaryDirectory() as temporary:
            out = Path(temporary)
            with (
                mock.patch.object(visual.VisualHarness, "launch_app", launch),
                mock.patch.object(
                    visual.VisualHarness,
                    "cleanup",
                    side_effect=runtime.HarnessFailure("CLEANUP_REAP_FAILED", "TimeoutExpired"),
                ),
            ):
                receipt = visual.capture_cell(
                    mock.Mock(),
                    out / "markturbo.exe",
                    out,
                    cell("review-result-questions"),
                    visual.SourceBinding("h" * 40, "t" * 40, False, None),
                    {"name": "markturbo.exe", "byte_count": 1, "sha256": "a" * 64},
                    (None,) * 5,
                    None,
                )

        self.assertEqual(receipt["status"], "FAILED")
        self.assertEqual(receipt["reason_code"], "CLEANUP_REAP_FAILED")
        self.assertEqual(receipt["failure_type"], "TimeoutExpired")

    def test_a_loopback_close_failure_still_removes_the_profile_and_writes_the_receipt(self) -> None:
        profiles: list[Path] = []
        real_mkdtemp = tempfile.mkdtemp

        def mkdtemp(**kwargs: Any) -> str:
            path = real_mkdtemp(**kwargs)
            profiles.append(Path(path))
            return path

        class StubServer:
            hold = False
            port = 4141
            base_url = "http://127.0.0.1:4141/v1/"
            request_count = 0
            refusal = None

            def start(self) -> None:
                return None

            def allow(self) -> None:
                return None

            def close(self) -> None:
                raise OSError("synthetic loopback close failure")

        harness = mock.Mock()
        harness.launch_app.side_effect = runtime.HarnessFailure("MAIN_WINDOW_UIA_TIMEOUT")
        target = cell("review-result-questions")
        with tempfile.TemporaryDirectory() as temporary:
            out = Path(temporary)
            with (
                mock.patch.object(visual.tempfile, "mkdtemp", mkdtemp),
                mock.patch.object(visual, "VisualHarness", return_value=harness),
                mock.patch.object(visual, "ReviewServer", return_value=StubServer()),
            ):
                receipt = visual.capture_cell(
                    mock.Mock(),
                    out / "markturbo.exe",
                    out,
                    target,
                    visual.SourceBinding("h" * 40, "t" * 40, False, None),
                    {"name": "markturbo.exe", "byte_count": 1, "sha256": "a" * 64},
                    (None,) * 5,
                    None,
                )
            stored = json.loads(
                (out / "cells" / target.cell_id / "receipt.json").read_text(encoding="utf-8")
            )

        self.assertEqual(receipt["status"], "FAILED")
        self.assertEqual(receipt["reason_code"], "REVIEW_SERVER_CLOSE_FAILED")
        self.assertEqual(receipt["failure_type"], "OSError")
        self.assertEqual(stored["reason_code"], "REVIEW_SERVER_CLOSE_FAILED")
        self.assertEqual(len(profiles), 1)
        self.assertFalse(profiles[0].exists())

    def test_a_failed_launch_writes_a_content_free_receipt_and_no_profile(self) -> None:
        profiles: list[Path] = []
        real_mkdtemp = tempfile.mkdtemp

        def mkdtemp(**kwargs: Any) -> str:
            path = real_mkdtemp(**kwargs)
            profiles.append(Path(path))
            return path

        def launch(_self: Any, target: Path | None, *_args: Any) -> None:
            self.assertEqual(target.name, visual.PLAN_NAME)
            # The WebView2 profile (`%LOCALAPPDATA%`) is the cell's own. The
            # harness resolves the profile, and a `%TEMP%` whose spelling is
            # an 8.3 or junction alias (`C:\Users\RUNNER~1\...`) would
            # otherwise compare two spellings of one directory.
            self.assertTrue(
                Path(os.environ["LOCALAPPDATA"])
                .resolve()
                .is_relative_to(profiles[0].resolve())
            )
            raise runtime.HarnessFailure("MAIN_WINDOW_UIA_TIMEOUT", "private document text")

        source = visual.SourceBinding("h" * 40, "t" * 40, False, None)
        with (
            tempfile.TemporaryDirectory() as temporary,
            mock.patch.object(visual.tempfile, "mkdtemp", mkdtemp),
            mock.patch.object(visual.VisualHarness, "launch_app", launch),
        ):
            out = Path(temporary)
            receipt = visual.capture_cell(
                mock.Mock(),
                out / "markturbo.exe",
                out,
                cell("review-result-questions"),
                source,
                {"name": "markturbo.exe", "byte_count": 1, "sha256": "a" * 64},
                (None,) * 5,
                None,
            )
            cell_root = out / "cells" / "en-us-review-result-questions-default-light"
            written = sorted(path.name for path in cell_root.iterdir())
            text = (cell_root / "receipt.json").read_text(encoding="utf-8")
        self.assertEqual(receipt["status"], "FAILED")
        self.assertEqual(receipt["reason_code"], "MAIN_WINDOW_UIA_TIMEOUT")
        self.assertEqual(receipt["failure_type"], "HarnessFailure")
        self.assertEqual(written, ["receipt.json"])
        self.assertEqual(len(profiles), 1)
        self.assertFalse(profiles[0].exists())
        self.assertNotIn(str(profiles[0]), text)
        self.assertNotIn(temporary, text)
        self.assertNotIn("Release plan", text)
        self.assertNotIn("private document text", text)


if __name__ == "__main__":
    unittest.main()
