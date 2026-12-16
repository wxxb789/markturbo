"""Unit tests for the Goal 07 native harness without launching a UI."""

from __future__ import annotations

import argparse
import ctypes
import json
import re
import shutil
import socket
import subprocess
import tempfile
import time
import tomllib
import unittest
from collections.abc import Callable
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit
from unittest import mock

from markturbo_tools.native import goal07 as HARNESS
from markturbo_tools.native import goal07_provider as PROVIDER
from markturbo_tools.native import (
    app as native_app,
    evidence as shared_evidence,
    lifecycle as native_lifecycle,
    runtime,
    win32 as native_win32,
)

from ._goal07_support import (
    ALL_ACCEPTED,
    CASE,
    DISK,
    EDITS,
    HASH,
    ONE_ACCEPTED,
    OwnedKernel,
    PIXEL_CELL_RESULTS,
    PIXEL_REQUIRED_CELL_RESULTS,
    PROPOSAL_AFTER,
    REVIEWED,
    STALE,
    assignment,
    assignment_value,
    assignments,
    bare_harness,
    boolean_properties,
    call_arguments,
    calls,
    colour_assignments,
    credential_target,
    declared_literals,
    fingerprint,
    fixture_declarations,
    fixture_elements,
    fixture_script,
    fixture_url_candidates,
    function_body,
    identifier_name,
    js_string_value,
    js_text_from_code_units,
    launch_owned,
    member_path,
    navigation_targets,
    negated_member_path,
    new_expressions,
    node_field,
    node_text,
    object_key_text,
    object_properties,
    observed_fixture_urls,
    only,
    owned_harness,
    passing_observations,
    portless_origins,
    prevented_guard,
    probe_requests,
    probe_urls,
    probe_variables,
    process_context,
    property_assignments,
    render_script_cell_layout,
    rendered_target,
    require_no_plaintext_credentials,
    required_attributes,
    resolved_declarations,
    script_nodes,
    script_tree,
    string_value,
    template_literals,
    template_text,
    valid_evidence,
    wait_once,
)

class StepTests(unittest.TestCase):
    """The UI steps the phases share."""

    def test_review_sends_its_shortcut_to_the_handed_back_keyboard_without_a_refocus(self) -> None:
        harness = bare_harness(
            focus_editor=mock.Mock(),
            win32=mock.Mock(),
            _approve_consent=mock.Mock(),
            wait_name=mock.Mock(),
        )
        app, provider = mock.Mock(hwnd=73), mock.Mock()
        harness.win32.foreground_focus.return_value = app.hwnd

        harness.run_review(app, provider)

        harness.focus_editor.assert_not_called()
        harness.win32.send_shortcut.assert_called_once_with(73, native_win32.VK_RETURN)
        harness._approve_consent.assert_called_once_with(
            app, "REVIEW_CONSENT_HOLD_FAILED", provider=provider,
            expected_request_count=0, open_gate=provider.grant_review_consent,
        )
        harness.wait_name.assert_called_once_with(
            app, HARNESS.REVIEW_RESULT_MARKER, "Text", "REVIEW_RESULT_UIA_TIMEOUT", 60.0
        )

    def test_review_never_sends_keys_to_a_different_native_owner(self) -> None:
        for focused in (0, 74):
            with self.subTest(focused=focused):
                harness = bare_harness(win32=mock.Mock(), focus_editor=mock.Mock())
                harness.win32.foreground_focus.return_value = focused

                with self.assertRaisesRegex(runtime.HarnessFailure, "WEB_TO_SOURCE_NATIVE_FOCUS_LOST"):
                    harness.run_review(mock.Mock(hwnd=73), mock.Mock())

                harness.win32.send_shortcut.assert_not_called()
                harness.win32.send_inputs.assert_not_called()
                harness.focus_editor.assert_not_called()

    def test_the_chain_is_bound_to_the_document_before_the_review(self) -> None:
        order = mock.Mock()
        harness = bare_harness(
            run_review=order.run_review,
            request_revision=order.request_revision,
            editor_source_text=HARNESS.EDITOR_SOURCE_TEXT,
        )
        app, provider = mock.Mock(), order.provider

        hunks = harness.review_and_revise(app, provider)

        self.assertEqual(hunks, 2)
        self.assertEqual(
            order.mock_calls,
            [
                mock.call.provider.begin_chain(HARNESS.EDITOR_SOURCE_TEXT),
                mock.call.run_review(app, provider),
                mock.call.request_revision(app, provider=provider, hunks=2),
            ],
        )

    def test_revision_request_submits_answer_prepares_and_waits_for_hunks(self) -> None:
        order = mock.Mock()
        harness = bare_harness()
        for name in ("_set_answer", "_press", "_approve_consent", "wait_name"):
            setattr(harness, name, getattr(order, name))
        app, provider = mock.Mock(), mock.Mock()

        harness.request_revision(app, provider=provider, hunks=2)

        self.assertEqual(
            order.mock_calls,
            [
                mock.call._set_answer(app, PROVIDER.ANSWER_TEXT),
                mock.call._press(app, HARNESS.PREPARE_REVISION_AUTOMATION_ID, "REVISION_PREPARE"),
                mock.call._approve_consent(
                    app,
                    "REVISION_CONSENT_HOLD_FAILED",
                    provider=provider,
                    expected_request_count=1,
                    open_gate=provider.grant_revision_consent,
                ),
                mock.call.wait_name(
                    app, "0 of 2 decided", "Text", "REVISION_PROPOSAL_UIA_TIMEOUT", 60.0
                ),
            ],
        )

    def typing_harness(self, accepted_value: Callable[[str], str]) -> tuple[HARNESS.Goal07Harness, list]:
        events: list[tuple[str, object]] = []
        value = mock.Mock(CurrentValue="")

        class Control:
            iface_value = value

            def set_focus(self) -> None:
                events.append(("focus", None))

        control = Control()
        harness = bare_harness(win32=mock.Mock())
        harness.ui_timeout = 0.05
        harness.find_control = lambda _app, automation_id, *_args: (
            events.append(("find", automation_id)) or control
        )
        harness.control_by_id = lambda *_args, **_kwargs: control

        def type_text(hwnd: int, text: str) -> None:
            events.append(("send-unicode", (hwnd, text)))
            value.CurrentValue = accepted_value(text)

        harness.win32.send_unicode.side_effect = type_text
        harness._press = lambda _app, name, code: events.append(("press", (name, code)))
        return harness, events

    def test_answer_input_uses_the_focused_unicode_keyboard_path(self) -> None:
        harness, events = self.typing_harness(lambda text: text)

        harness._set_answer(mock.Mock(hwnd=41), "kept intent")

        self.assertEqual(
            events,
            [
                ("find", HARNESS.REVIEW_ANSWER_INPUT_AUTOMATION_ID),
                ("focus", None),
                ("send-unicode", (41, "kept intent")),
                ("press", (HARNESS.REVIEW_ANSWER_AUTOMATION_ID, "REVIEW_ANSWER_SUBMIT")),
            ],
        )

    def test_answer_input_times_out_before_submitting_a_wrong_value(self) -> None:
        harness, events = self.typing_harness(lambda _text: "other")

        with self.assertRaisesRegex(runtime.HarnessFailure, "REVIEW_ANSWER_INPUT_TIMEOUT"):
            harness._set_answer(mock.Mock(hwnd=41), "kept intent")
        self.assertNotIn("press", [event for event, _ in events])

    def test_decisions_wait_for_each_count_and_the_next_docked_hunk(self) -> None:
        harness = bare_harness()
        events: list[tuple[str, object]] = []
        # The decided hunk stays docked with its word for one poll, then the
        # next undecided hunk comes forward.
        docked_word = iter([True, False])
        harness._press = lambda _app, name, _code: events.append(("press", name))
        harness.wait_name = lambda _app, name, *_args: events.append(("wait", name))

        def name_present(_app, name, control_type):
            self.assertIn(name, HARNESS.REVISION_DECISION_WORDS)
            self.assertEqual(control_type, "Text")
            present = next(docked_word, False) if name == "Accepted" else False
            events.append(("docked", name)) if present else None
            return present

        harness.name_present = name_present

        harness.decide_hunks(mock.Mock(), [True, False], 2)
        harness.undo_decision(mock.Mock(), 1, 2)
        harness.decide_hunks(mock.Mock(), [True], 2, decided=1)
        harness.done(mock.Mock(), HARNESS.REVISION_APPLIED)

        self.assertEqual(
            events,
            [
                ("press", HARNESS.REVISION_ACCEPT_AUTOMATION_ID),
                ("wait", "1 of 2 decided"),
                ("docked", "Accepted"),
                ("press", HARNESS.REVISION_REJECT_AUTOMATION_ID),
                ("wait", "2 of 2 decided"),
                ("press", HARNESS.REVISION_UNDO_AUTOMATION_ID),
                ("wait", "1 of 2 decided"),
                ("press", HARNESS.REVISION_ACCEPT_AUTOMATION_ID),
                ("wait", "2 of 2 decided"),
                ("press", HARNESS.REVISION_DONE_AUTOMATION_ID),
                ("wait", HARNESS.REVISION_APPLIED),
            ],
        )

    def test_copy_reads_the_os_clipboard_after_clearing_it(self) -> None:
        order = mock.Mock()
        harness = bare_harness()
        for name in (
            "read_text_clipboard", "write_text_clipboard", "find_control", "click_control",
            "wait_clipboard_text",
        ):
            setattr(harness, name, getattr(order, name))
        order.wait_clipboard_text.return_value = "approved"
        app = mock.Mock()

        self.assertEqual(harness.copy_approved(app), "approved")
        self.assertEqual(
            order.mock_calls,
            [
                mock.call.write_text_clipboard(None),
                mock.call.find_control(
                    app, HARNESS.REVISION_COPY_AUTOMATION_ID, "Button",
                    "REVISION_COPY_UIA_TIMEOUT", "REVISION_COPY_UIA_CONTRACT_MISMATCH",
                ),
                mock.call.click_control(order.find_control.return_value, "REVISION_COPY_CLICK_FAILED"),
                mock.call.wait_clipboard_text("REVISION_COPY_CLIPBOARD_TIMEOUT"),
            ],
        )

    def test_proposal_text_joins_only_the_exposed_group_text_lines(self) -> None:
        def child(name: object, control_type: str = "Text") -> object:
            item = mock.Mock()
            item.element_info.name = name
            item.element_info.control_type = control_type
            return item

        group = mock.Mock()
        group.element_info.name = HARNESS.REVISION_PROPOSAL_AFTER_NAME
        group.children.return_value = [
            child("approved"), child("Accept", "Button"), child(None), child("preview"),
        ]
        harness = bare_harness(find_control=mock.Mock(return_value=group))

        def texts() -> str:
            return harness._named_texts(
                mock.Mock(),
                HARNESS.REVISION_PROPOSAL_AFTER_AUTOMATION_ID,
                HARNESS.REVISION_PROPOSAL_AFTER_NAME,
                "P",
            )

        self.assertEqual(texts(), "approved\npreview")
        self.assertEqual(harness.find_control.call_args.args[2], "Group")

        group.children.return_value = [child("Accept", "Button")]
        with self.assertRaisesRegex(runtime.HarnessFailure, "P_TEXT_UNAVAILABLE"):
            texts()

        group.children.return_value = [child("approved")]
        group.element_info.name = "Something else"
        with self.assertRaisesRegex(runtime.HarnessFailure, "P_UIA_CONTRACT_MISMATCH"):
            texts()

    def test_press_requires_foreground_first_and_finds_the_control_by_id(self) -> None:
        events: list[str] = []
        harness = bare_harness(win32=mock.Mock())
        harness.win32.require_foreground.side_effect = lambda *_args: events.append("foreground")
        harness.find_control = lambda _app, automation_id, control_type, *_args: (
            events.append(f"find-{automation_id}-{control_type}") or object()
        )
        harness.click_control = lambda _control, failure: events.append(f"click-{failure}")

        harness._press(mock.Mock(hwnd=41), HARNESS.REVISION_ACCEPT_AUTOMATION_ID, "REVISION_ACCEPT")

        self.assertEqual(
            events,
            ["foreground", "find-revision-accept-Button", "click-REVISION_ACCEPT_CLICK_FAILED"],
        )


class ConsentTests(unittest.TestCase):
    def test_consent_gate_rejects_any_pre_click_request_snapshot(self) -> None:
        harness = bare_harness(win32=mock.Mock(), find_control=lambda *_args, **_kwargs: object())
        events: list[str] = []

        class FakeProvider:
            def request_snapshot(self) -> dict[str, int | bool]:
                return {"request_count": 1, "invalid_request": False}

            def dispatch_consent_click(self, _count: int, click: Callable[[], None]) -> None:
                events.append("marker")
                click()

        with self.assertRaisesRegex(runtime.HarnessFailure, "REVIEW_REQUEST_BEFORE_CONSENT_CLICK"):
            harness._approve_consent(
                mock.Mock(process=mock.Mock(pid=7), hwnd=8),
                "REVIEW_CONSENT_HOLD_FAILED",
                provider=FakeProvider(),
                expected_request_count=0,
                open_gate=lambda: events.append("gate"),
            )
        self.assertEqual(events, [])

    def test_consent_gate_records_rejected_request_before_click(self) -> None:
        harness = bare_harness()
        provider = mock.Mock()
        provider.request_snapshot.return_value = {"request_count": 0, "invalid_request": True}
        with self.assertRaisesRegex(runtime.HarnessFailure, "REVISION_REQUEST_BEFORE_CONSENT_CLICK"):
            harness._open_consent_gate(provider, 1, lambda: None)

    def test_consent_dispatch_requires_request_count_and_gate(self) -> None:
        harness = bare_harness(
            win32=mock.Mock(),
            find_control=lambda *_args, **_kwargs: object(),
            hold_control=mock.Mock(),
        )
        provider = mock.Mock()
        app = mock.Mock(process=mock.Mock(pid=7), hwnd=8)

        for expected_request_count, open_gate in ((None, lambda: None), (0, None)):
            with self.subTest(expected_request_count=expected_request_count), self.assertRaisesRegex(
                runtime.HarnessFailure, "CONSENT_GATE_CONFIGURATION_INVALID"
            ):
                harness._approve_consent(
                    app,
                    "REVIEW_CONSENT_CLICK_FAILED",
                    provider=provider,
                    expected_request_count=expected_request_count,
                    open_gate=open_gate,
                )
        provider.dispatch_consent_click.assert_not_called()
        harness.hold_control.assert_not_called()

    def test_consent_gate_opens_before_the_consent_hold(self) -> None:
        events: list[str] = []
        send = object()

        class FakeProvider:
            requests = 0

            def request_snapshot(self) -> dict[str, int | bool]:
                events.append(f"snapshot-{self.requests}")
                return {"request_count": self.requests, "invalid_request": False}

            def dispatch_consent_click(self, count: int, click: Callable[[], None]) -> None:
                events.append(f"marker-{count}")
                click()

        provider = FakeProvider()

        def hold(_app: Any, control: Any, seconds: float, failure: str) -> None:
            events.append(f"hold-{control is send}-{seconds}-{failure}")
            # The held send reaches the loopback while the hold runs.
            provider.requests += 1

        harness = bare_harness(
            find_control=lambda _app, automation_id, *_args: (
                send if automation_id == HARNESS.CONSENT_SEND_AUTOMATION_ID else None
            ),
            hold_control=hold,
        )

        harness._approve_consent(
            mock.Mock(process=mock.Mock(pid=7), hwnd=8),
            "REVIEW_CONSENT_HOLD_FAILED",
            provider=provider,
            expected_request_count=0,
            open_gate=lambda: events.append("gate"),
        )

        self.assertEqual(
            events,
            [
                "snapshot-0",
                "gate",
                "marker-0",
                f"hold-True-{HARNESS.CONSENT_HOLD_SECONDS}-REVIEW_CONSENT_HOLD_FAILED",
                "snapshot-1",
            ],
        )
        self.assertEqual(HARNESS.CONSENT_HOLD_SECONDS, 1.8)

    def test_a_hold_whose_request_never_arrives_fails_fast_with_its_operation(self) -> None:
        # A real loopback that never receives the Review request; the card
        # stays open, so the shared step holds once more before it fails.
        holds: list[object] = []
        harness = bare_harness(
            find_control=lambda *_args: object(),
            hold_control=lambda _app, control, *_args: holds.append(control),
            control_by_id=lambda *_args, **_kwargs: object(),
        )
        with (
            PROVIDER.LoopbackRevisionServer() as server,
            mock.patch.object(HARNESS, "REQUEST_SENT_TIMEOUT_SECONDS", 0.2),
            self.assertRaisesRegex(runtime.HarnessFailure, "^REVIEW_REQUEST_NOT_SENT$"),
        ):
            server.begin_chain(HARNESS.EDITOR_SOURCE_TEXT)
            harness._approve_consent(
                mock.Mock(hwnd=8),
                "REVIEW_CONSENT_HOLD_FAILED",
                provider=server,
                expected_request_count=0,
                open_gate=server.grant_review_consent,
            )

        self.assertEqual(len(holds), 2)
        # A card that closed without a request fails after one hold.
        harness.control_by_id = lambda *_args, **_kwargs: None
        holds.clear()
        with (
            PROVIDER.LoopbackRevisionServer() as server,
            mock.patch.object(HARNESS, "REQUEST_SENT_TIMEOUT_SECONDS", 0.2),
            self.assertRaisesRegex(runtime.HarnessFailure, "^REVIEW_REQUEST_NOT_SENT$"),
        ):
            server.begin_chain(HARNESS.EDITOR_SOURCE_TEXT)
            harness._approve_consent(
                mock.Mock(hwnd=8),
                "REVIEW_CONSENT_HOLD_FAILED",
                provider=server,
                expected_request_count=0,
                open_gate=server.grant_review_consent,
            )
        self.assertEqual(len(holds), 1)

        # The Revision hold counts from the Review already received.
        provider = mock.Mock()
        provider.request_snapshot.return_value = {"request_count": 1, "invalid_request": False}
        with (
            mock.patch.object(HARNESS, "REQUEST_SENT_TIMEOUT_SECONDS", 0.2),
            self.assertRaisesRegex(runtime.HarnessFailure, "^REVISION_REQUEST_NOT_SENT$"),
        ):
            harness._wait_request_sent(provider, 1)
        self.assertEqual(HARNESS.REQUEST_SENT_TIMEOUT_SECONDS, 5.0)

    def test_a_refused_request_fails_with_the_loopback_code_not_as_unsent(self) -> None:
        harness = bare_harness()
        provider = mock.Mock()
        provider.request_snapshot.return_value = {"request_count": 0, "invalid_request": True}
        provider.verify_chain.side_effect = runtime.HarnessFailure("LOOPBACK_STREAM_MODE_MISMATCH")
        with self.assertRaisesRegex(runtime.HarnessFailure, "^LOOPBACK_STREAM_MODE_MISMATCH$"):
            harness._wait_request_sent(provider, 0)


class ProfileAndFixtureTests(unittest.TestCase):
    def test_runtime_fixture_fingerprints_require_substituted_port_bytes(self) -> None:
        probes = mock.Mock(tcp_port=43123, udp_port=43124)
        runtime_source = HARNESS.fixture_source(probes)
        accepted_template = HARNESS.apply_edits(
            HARNESS.EDITOR_SOURCE_BYTES, EDITS[:1]
        ).decode("utf-8")
        accepted_runtime = accepted_template.replace(
            HARNESS.TCP_PORT_TOKEN, str(probes.tcp_port)
        ).replace(HARNESS.UDP_PORT_TOKEN, str(probes.udp_port))
        observed: dict[str, Any] = {}

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / HARNESS.FIXTURE_FILE
            invalid_disk_sources = (
                ("template", HARNESS.SOURCE_BYTES),
                (
                    "wrong-port",
                    runtime_source.replace(
                        f'const tcpPort = "{probes.tcp_port}";',
                        f'const tcpPort = "{probes.tcp_port + 1}";',
                    ).encode("utf-8"),
                ),
            )
            for label, invalid in invalid_disk_sources:
                path.write_bytes(invalid)
                with self.subTest(disk_source=label):
                    with self.assertRaisesRegex(
                        runtime.HarnessFailure,
                        "^WEB_SECURITY_FIXTURE_DISK_BYTES_UNEXPECTED$",
                    ):
                        with HARNESS.phase("WEB_SECURITY"):
                            HARNESS.record(
                                observed,
                                "web_security_disk_before",
                                HARNESS.fixture_fingerprint(path, probes),
                            )

            path.write_bytes(runtime_source.encode("utf-8"))
            with HARNESS.phase("WEB_SECURITY"):
                HARNESS.record(
                    observed,
                    "web_security_disk_before",
                    HARNESS.fixture_fingerprint(path, probes),
                )
            self.assertEqual(observed["web_security_disk_before"], DISK.evidence())

        observed = {}
        with HARNESS.phase("DECISIONS"):
            HARNESS.record(
                observed,
                "decisions_clipboard_copied",
                HARNESS.clipboard_fingerprint(accepted_runtime, probes),
            )
        self.assertEqual(observed["decisions_clipboard_copied"], ONE_ACCEPTED.evidence())

        invalid_clipboard_sources = (
            (
                "template",
                accepted_template,
                "^DECISIONS_CLIPBOARD_BYTES_UNEXPECTED$",
            ),
            (
                "wrong-port",
                accepted_runtime.replace(
                    f'const tcpPort = "{probes.tcp_port}";',
                    f'const tcpPort = "{probes.tcp_port + 1}";',
                ),
                "^DECISIONS_CLIPBOARD_BYTES_UNEXPECTED$",
            ),
        )
        for label, invalid, code in invalid_clipboard_sources:
            with self.subTest(clipboard_source=label):
                with self.assertRaisesRegex(runtime.HarnessFailure, code):
                    with HARNESS.phase("DECISIONS"):
                        HARNESS.record(
                            {},
                            "decisions_clipboard_copied",
                            HARNESS.clipboard_fingerprint(invalid, probes),
                        )

    def test_loopback_profile_is_keyless_and_uses_only_a_process_synthetic_key(self) -> None:
        settings = tomllib.loads(
            HARNESS.review_settings_document("http://127.0.0.1:4141/v1/").decode("utf-8")
        )
        self.assertEqual(settings["model-provider"], "openai-responses")
        require_no_plaintext_credentials(settings)
        self.assertEqual(
            settings["model-environment-key-identity"],
            credential_target("http://127.0.0.1:4141/v1/"),
        )
        harness = bare_harness(_credential="markturbo-goal07-loopback-key")
        self.assertEqual(harness.openai_api_key_for_child(), "markturbo-goal07-loopback-key")

    def test_the_keyless_profile_check_rejects_a_seeded_legacy_credential(self) -> None:
        settings = tomllib.loads(
            HARNESS.review_settings_document("http://127.0.0.1:4141/v1/").decode("utf-8")
            + 'translate-api-key = "synthetic"\n'
        )
        with self.assertRaisesRegex(AssertionError, "translate-api-key"):
            require_no_plaintext_credentials(settings)

    def test_harness_credentials_are_fresh_uuid_values(self) -> None:
        with mock.patch.object(native_app.NativeHarness, "__init__", return_value=None):
            first = HARNESS.Goal07Harness()
            second = HARNESS.Goal07Harness()
        self.assertRegex(first.openai_api_key_for_child(), r"^markturbo-goal07-[0-9a-f]{32}$")
        self.assertRegex(second.openai_api_key_for_child(), r"^markturbo-goal07-[0-9a-f]{32}$")
        self.assertNotEqual(first.openai_api_key_for_child(), second.openai_api_key_for_child())

    def test_apply_edits_rejects_invalid_ranges_duplicate_offsets_and_oversized_output(self) -> None:
        invalid = [
            {"range": {"start": -1, "end": 0}, "expected_source": "", "replacement": "x"},
            {"range": {"start": 0, "end": 4}, "expected_source": "abc", "replacement": "x"},
        ]
        for edit in invalid:
            with self.subTest(edit=edit), self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
                HARNESS.apply_edits(b"abc", [edit])

        split_character = {"range": {"start": 1, "end": 1}, "expected_source": "", "replacement": "x"}
        with self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
            HARNESS.apply_edits("é".encode("utf-8"), [split_character])

        duplicate_insertions = [
            {"range": {"start": 1, "end": 1}, "expected_source": "", "replacement": "x"},
            {"range": {"start": 1, "end": 1}, "expected_source": "", "replacement": "y"},
        ]
        with self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
            HARNESS.apply_edits(b"abc", duplicate_insertions)

        overlapping = [
            {"range": {"start": 0, "end": 2}, "expected_source": "ab", "replacement": "x"},
            {"range": {"start": 1, "end": 3}, "expected_source": "bc", "replacement": "y"},
        ]
        with self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
            HARNESS.apply_edits(b"abc", overlapping)

        with mock.patch.object(HARNESS, "MAX_EDIT_OUTPUT_BYTES", 3):
            oversized = {"range": {"start": 0, "end": 1}, "expected_source": "a", "replacement": "xxxx"}
            with self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
                HARNESS.apply_edits(b"abc", [oversized])

        no_op = {"range": {"start": 0, "end": 1}, "expected_source": "a", "replacement": "a"}
        with self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
            HARNESS.apply_edits(b"abc", [no_op])

        with mock.patch.object(HARNESS, "MAX_EDIT_OUTPUT_BYTES", 4):
            subset_only_oversized = [
                {"range": {"start": 0, "end": 3}, "expected_source": "abc", "replacement": ""},
                {"range": {"start": 4, "end": 4}, "expected_source": "", "replacement": "xyz"},
            ]
            with self.assertRaisesRegex(ValueError, "invalid native fixture edit"):
                HARNESS.apply_edits(b"abcd", subset_only_oversized)


if __name__ == "__main__":
    unittest.main()
