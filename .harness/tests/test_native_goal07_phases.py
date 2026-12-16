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
    PROBE_HOST,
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

class PhaseTests(unittest.TestCase):
    def test_pixel_capture_locates_webview_before_window_capture(self) -> None:
        from PIL import Image

        from markturbo_tools.native import visual

        seen_calls: list[str] = []
        app = mock.Mock(hwnd=73)
        app.window = object()
        win32 = mock.Mock()
        harness = bare_harness(win32=win32)
        window = mock.Mock()
        window.webview_rect.side_effect = lambda _timeout: seen_calls.append("rect") or (10, 20, 50, 60)
        image = Image.new("RGB", (100, 90), (255, 255, 255))

        def capture(_hwnd: int) -> Any:
            seen_calls.append("capture")
            return image

        with (
            mock.patch.object(visual, "AppWindow", return_value=window),
            mock.patch.object(visual, "capture_window", side_effect=capture),
            mock.patch.object(HARNESS, "detect_fixture_cells", return_value=PIXEL_CELL_RESULTS) as detect,
        ):
            results = harness.read_fixture_cell_results(app)

        self.assertEqual(seen_calls, ["rect", "capture"])
        self.assertEqual(results, PIXEL_CELL_RESULTS)
        self.assertEqual(detect.call_args.args[0].size, (40, 40))

    def web_security_harness(
        self, focus_returns: bool
    ) -> tuple[HARNESS.Goal07Harness, mock.Mock, mock.Mock]:
        order = mock.Mock()
        app = mock.Mock(hwnd=73)
        win32 = mock.Mock()
        win32.foreground_focus.return_value = app.hwnd if focus_returns else 0
        win32.foreground_window.return_value = app.hwnd
        win32.visible_top_level_windows.return_value = (app.hwnd,)
        app.process.poll.return_value = None
        app.process.active_process_ids.return_value = (73, 74)
        probes = mock.Mock()
        probes.snapshot.return_value = {"tcp_contacts": 0, "udp_contacts": 0}
        harness = bare_harness(win32=win32, network_probes=probes)
        order.read_fixture_cell_results.side_effect = [
            list(PIXEL_CELL_RESULTS),
            *([[]] * 8),
        ]
        for name in ("set_compatibility", "view_command", "read_fixture_cell_results", "editor_control"):
            setattr(harness, name, getattr(order, name))
        return harness, order, app

    def test_web_phase_checks_pixel_cells_before_network_and_window_then_hands_keyboard_back(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(
                HARNESS.time, "monotonic", side_effect=[0.0, 0.1, 0.2, 0.3]
            ) as monotonic,
        ):
            observed = harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(
            order.mock_calls,
            [
                mock.call.set_compatibility(app, True),
                mock.call.view_command(app, "Preview"),
                *([mock.call.read_fixture_cell_results(app)] * 6),
                mock.call.view_command(app, "Edit"),
                mock.call.editor_control(app),
                mock.call.set_compatibility(app, False),
            ],
        )
        self.assertEqual(monotonic.call_count, 4)
        self.assertEqual(
            observed,
            {
                "web_security_disk_before": DISK.evidence(),
                "web_security_cell_results": list(PIXEL_CELL_RESULTS),
                "web_security_post_navigation_cell_results": [],
                "web_security_navigation_assigned_observed": True,
                "web_security_window_count": 1,
                "web_security_tcp_contact_count": 0,
                "web_security_udp_contact_count": 0,
            },
        )
        harness.win32.sleep.assert_has_calls(
            [mock.call(HARNESS.NETWORK_PROBE_SETTLE_SECONDS)]
        )
        harness.win32.visible_top_level_windows.assert_called_once_with((73, 74))
        harness.win32.foreground_window.assert_called_once_with()
        harness.network_probes.snapshot.assert_called_once_with()

    def test_web_phase_fails_when_sample_two_still_shows_the_fixture(self) -> None:
        for post_navigation_cells in (PIXEL_CELL_RESULTS, PIXEL_CELL_RESULTS[:-1], [True]):
            with self.subTest(post_navigation_cells=post_navigation_cells):
                harness, order, app = self.web_security_harness(focus_returns=True)
                order.read_fixture_cell_results.side_effect = [
                    list(PIXEL_CELL_RESULTS),
                    list(post_navigation_cells),
                ]
                with (
                    mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
                    mock.patch.object(HARNESS, "wait_until", side_effect=wait_once),
                    self.assertRaisesRegex(
                        runtime.HarnessFailure, "SELF_NAVIGATION_FRAME_NOT_REPLACED"
                    ),
                ):
                    harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

                self.assertEqual(order.read_fixture_cell_results.call_count, 2)
                harness.network_probes.snapshot.assert_not_called()
                harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_does_not_accept_an_empty_frame_before_assignment(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [list(PIXEL_REQUIRED_CELL_RESULTS), []]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(HARNESS, "wait_until", side_effect=wait_once),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "SELF_NAVIGATION_ASSIGNED_NOT_OBSERVED"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(order.read_fixture_cell_results.call_count, 2)
        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_reports_stable_empty_frame_without_observing_assignment(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [list(PIXEL_REQUIRED_CELL_RESULTS)] + [[]] * 4

        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(time, "perf_counter", side_effect=[0, 0, 0, 0, 1, 2, 2.9, 3]),
            mock.patch.object(time, "sleep"),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "SELF_NAVIGATION_ASSIGNED_NOT_OBSERVED"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(order.read_fixture_cell_results.call_count, 5)
        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_observes_assignment_with_slow_samples(self) -> None:
        sample_duration = 0.92
        for assigned in (True, False):
            with self.subTest(assigned=assigned):
                harness, order, app = self.web_security_harness(focus_returns=True)
                now = 0.0
                assigned_at: float | None = None
                first_sample = True

                def advance(seconds: float) -> None:
                    nonlocal now
                    now += seconds

                def read_sample(_app: Any) -> list[bool]:
                    nonlocal first_sample, assigned_at
                    advance(sample_duration)
                    if first_sample:
                        first_sample = False
                        if assigned:
                            assigned_at = now
                        return list(PIXEL_REQUIRED_CELL_RESULTS)
                    if (
                        assigned_at is not None
                        and now - assigned_at
                        < HARNESS.SELF_NAVIGATION_ASSIGNMENT_DELAY_MILLISECONDS / 1000
                    ):
                        return list(PIXEL_CELL_RESULTS)
                    return []

                order.read_fixture_cell_results.side_effect = read_sample
                with (
                    mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
                    mock.patch.object(time, "perf_counter", lambda: now),
                    mock.patch.object(HARNESS.time, "monotonic", lambda: now),
                    mock.patch.object(time, "sleep", advance),
                ):
                    if assigned:
                        observed = harness.phase_web_security(
                            app, order.provider, Path(HARNESS.FIXTURE_FILE)
                        )
                        self.assertIs(observed["web_security_navigation_assigned_observed"], True)
                        harness.network_probes.snapshot.assert_called_once_with()
                    else:
                        with self.assertRaisesRegex(
                            runtime.HarnessFailure, "SELF_NAVIGATION_ASSIGNED_NOT_OBSERVED"
                        ):
                            harness.phase_web_security(
                                app, order.provider, Path(HARNESS.FIXTURE_FILE)
                            )
                        harness.network_probes.snapshot.assert_not_called()

    def test_web_phase_does_not_treat_a_failed_sample_two_capture_as_empty(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [
            list(PIXEL_CELL_RESULTS),
            runtime.HarnessFailure("WEBVIEW_PIXEL_REGION_INVALID"),
        ]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(HARNESS, "wait_until", side_effect=wait_once),
            self.assertRaisesRegex(runtime.HarnessFailure, "WEBVIEW_PIXEL_REGION_INVALID"),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(order.read_fixture_cell_results.call_count, 2)
        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_allows_missing_assigned_cell_in_sample_one(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [
            list(PIXEL_REQUIRED_CELL_RESULTS),
            list(PIXEL_CELL_RESULTS),
            [],
            [],
            [],
            [],
            [],
        ]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(
                HARNESS.time, "monotonic", side_effect=[0.0, 0.1, 0.2, 0.3]
            ),
        ):
            observed = harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(observed["web_security_cell_results"], PIXEL_REQUIRED_CELL_RESULTS)
        self.assertIs(observed["web_security_navigation_assigned_observed"], True)
        self.assertEqual(order.read_fixture_cell_results.call_count, 7)
        harness.network_probes.snapshot.assert_called_once_with()
        harness.win32.visible_top_level_windows.assert_called_once_with((73, 74))

    def test_web_phase_resamples_after_network_settle(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [
            list(PIXEL_CELL_RESULTS),
            [],
            [],
            [],
            [],
            list(PIXEL_CELL_RESULTS),
        ]

        def verify_stable_samples(_seconds: float) -> None:
            self.assertEqual(order.read_fixture_cell_results.call_count, 5)

        harness.win32.sleep.side_effect = verify_stable_samples
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(
                HARNESS.time, "monotonic", side_effect=[0.0, 0.1, 0.2, 0.3]
            ),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "SELF_NAVIGATION_FRAME_NOT_REPLACED"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(order.read_fixture_cell_results.call_count, 6)
        harness.win32.sleep.assert_called_once_with(HARNESS.NETWORK_PROBE_SETTLE_SECONDS)
        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_resets_absence_interval_after_a_failed_sample(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [
            list(PIXEL_CELL_RESULTS),
            [],
            RuntimeError("sample failed"),
            [],
            [],
            [],
            [],
            [],
        ]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(
                HARNESS.time, "monotonic", side_effect=[0.0, 0.2, 0.3, 0.4, 0.5]
            ) as monotonic,
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(monotonic.call_count, 5)
        self.assertEqual(order.read_fixture_cell_results.call_count, 8)
        harness.network_probes.snapshot.assert_called_once_with()

    def test_web_phase_fails_when_sample_one_is_blank(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [[], []]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(HARNESS, "wait_until", side_effect=wait_once),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "SELF_NAVIGATION_PREPARE_NOT_VISIBLE"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_fails_when_sample_two_is_never_read(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)

        def skip_navigation_sample(check: Callable[[], Any], *_args: Any, **_kwargs: Any) -> Any:
            if order.read_fixture_cell_results.call_count == 0:
                return wait_once(check, 1, "PIXEL_CELLS_TIMEOUT")
            return True

        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(HARNESS, "wait_until", side_effect=skip_navigation_sample),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "SELF_NAVIGATION_SAMPLE_TWO_NOT_OBSERVED"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(order.read_fixture_cell_results.call_count, 1)
        harness.network_probes.snapshot.assert_not_called()

    def test_unpainted_attempt_cell_fails_before_network_or_window_verdict(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        incomplete = list(PIXEL_REQUIRED_CELL_RESULTS)
        incomplete[1] = False
        order.read_fixture_cell_results.side_effect = [incomplete]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(HARNESS, "wait_until", side_effect=wait_once),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "PIXEL_CELLS_TIMEOUT"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()
        order.editor_control.assert_not_called()
        order.set_compatibility.assert_called_once_with(app, True)
        order.view_command.assert_called_once_with(app, "Preview")

    def test_web_phase_fails_when_final_self_navigation_contacts_the_counted_listener(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
            self.assertIn(f'const tcpPort = "{probes.tcp_port}";', source)
            self.assertIn('location.href = "https://127.0.0.1:" + tcpPort + "/";', source)
            variables = probe_variables(probes.tcp_port, probes.udp_port)
            self.assertIn(
                f"https://{PROBE_HOST}:{probes.tcp_port}",
                observed_fixture_urls(source, variables),
            )
            with socket.create_connection(("127.0.0.1", probes.tcp_port), timeout=1.0):
                pass
            harness.network_probes = probes
            with (
                mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
                self.assertRaisesRegex(runtime.HarnessFailure, "TCP_CONTACT_COUNT_UNEXPECTED"),
            ):
                harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        harness.win32.visible_top_level_windows.assert_not_called()
        order.set_compatibility.assert_called_once_with(app, True)
        order.view_command.assert_called_once_with(app, "Preview")
        order.editor_control.assert_not_called()


    def test_probe_listeners_bind_ephemeral_loopback_ports_and_count_only_contacts(self) -> None:
        with HARNESS.NetworkProbeListeners() as probes:
            self.assertGreater(probes.tcp_port, 0)
            self.assertGreater(probes.udp_port, 0)
            self.assertEqual(probes._tcp_socket.getsockname()[0], "127.0.0.1")
            self.assertEqual(probes._udp_socket.getsockname()[0], "127.0.0.1")
            with socket.create_connection(("127.0.0.1", probes.tcp_port), timeout=1.0):
                pass
            udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            try:
                udp.sendto(b"probe", ("127.0.0.1", probes.udp_port))
            finally:
                udp.close()
            self.assertEqual(probes.snapshot(), {"tcp_contacts": 1, "udp_contacts": 1})

    def test_listener_failure_cannot_be_reported_as_zero_contacts(self) -> None:
        class FailingListener:
            def accept(self):
                raise OSError("fixture socket failure")

        probes = HARNESS.NetworkProbeListeners()
        probes._started = True
        probes._tcp_socket = FailingListener()
        with self.assertRaisesRegex(runtime.HarnessFailure, "NETWORK_PROBE_LISTENER_FAILED"):
            probes.snapshot()

    def test_web_phase_requires_about_to_navigate_in_sample_one(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        order.read_fixture_cell_results.side_effect = [[*PIXEL_CELL_RESULTS[:-2], False, True], []]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(HARNESS, "wait_until", side_effect=wait_once),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "^SELF_NAVIGATION_PREPARE_NOT_VISIBLE$"
            ),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))
        order.set_compatibility.assert_called_once_with(app, True)
        order.view_command.assert_called_once_with(app, "Preview")
        order.read_fixture_cell_results.assert_called_once_with(app)
        harness.network_probes.snapshot.assert_not_called()
        harness.win32.visible_top_level_windows.assert_not_called()

    def test_web_phase_fails_if_a_popup_creates_an_extra_owned_window(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        harness.win32.visible_top_level_windows.return_value = (app.hwnd, 93)
        harness.win32.window_facts.return_value = {
            "category": "app_window",
            "owned_by_main": True,
            "process_image": "markturbo",
        }
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            self.assertRaises(runtime.HarnessFailure) as raised,
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))
        self.assertEqual(raised.exception.code, "APP_WINDOW_COUNT_UNEXPECTED")
        harness.win32.window_facts.assert_called_once_with(93, app.hwnd)
        self.assertEqual(
            raised.exception.observations,
            {HARNESS.EXTRA_WINDOW_OBSERVATION_KEY: [harness.win32.window_facts()]},
        )
        order.set_compatibility.assert_called_once_with(app, True)
        order.view_command.assert_called_once_with(app, "Preview")
        order.editor_control.assert_not_called()

    def test_web_phase_fails_when_a_new_window_leaves_the_app_foreground(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=True)
        harness.win32.foreground_window.return_value = 93
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            self.assertRaisesRegex(runtime.HarnessFailure, "APP_WINDOW_FOREGROUND_LOST"),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))
        harness.win32.visible_top_level_windows.assert_called_once_with((73, 74))

    def test_web_phase_fails_while_the_web_view_keeps_the_keyboard(self) -> None:
        harness, order, app = self.web_security_harness(focus_returns=False)
        harness.ui_timeout = 0.01
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            mock.patch.object(
                HARNESS.time, "monotonic", side_effect=[0.0, 0.1, 0.2, 0.3]
            ),
            self.assertRaisesRegex(runtime.HarnessFailure, "WEB_TO_SOURCE_NATIVE_FOCUS_TIMEOUT"),
        ):
            harness.phase_web_security(app, order.provider, Path(HARNESS.FIXTURE_FILE))

        order.set_compatibility.assert_called_once_with(app, True)

    def decisions_harness(self, accept_offered: bool = False) -> tuple[HARNESS.Goal07Harness, mock.Mock]:
        order = mock.Mock()
        probes = mock.Mock(tcp_port=43123, udp_port=54234)
        harness = bare_harness(network_probes=probes)
        for name in (
            "review_and_revise", "_named_texts", "editor_fingerprint", "decide_hunks",
            "undo_decision", "copy_approved", "replace_editor", "wait_name", "control_absent",
            "done", "menu_command",
        ):
            setattr(harness, name, getattr(order, name))
        order.review_and_revise.return_value = len(EDITS)
        order._named_texts.return_value = PROPOSAL_AFTER
        order.editor_fingerprint.side_effect = [REVIEWED, ONE_ACCEPTED]
        accepted_template = HARNESS.apply_edits(
            HARNESS.EDITOR_SOURCE_BYTES, EDITS[:1]
        ).decode("utf-8")
        order.copy_approved.return_value = accepted_template.replace(
            HARNESS.TCP_PORT_TOKEN, str(probes.tcp_port)
        ).replace(HARNESS.UDP_PORT_TOKEN, str(probes.udp_port))
        order.replace_editor.return_value = STALE
        order.control_absent.return_value = not accept_offered
        return harness, order

    def test_decisions_phase_walks_accept_reject_undo_copy_stale_and_done(self) -> None:
        harness, order = self.decisions_harness()
        app, provider = mock.Mock(hwnd=73), order.provider
        with mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK):
            observed = harness.phase_decisions(app, provider, Path(HARNESS.FIXTURE_FILE))

        self.assertEqual(
            order.mock_calls,
            [
                mock.call.review_and_revise(app, provider),
                mock.call._named_texts(
                    app, HARNESS.REVISION_PROPOSAL_AFTER_AUTOMATION_ID,
                    HARNESS.REVISION_PROPOSAL_AFTER_NAME, "REVISION_PROPOSAL_AFTER",
                ),
                mock.call.editor_fingerprint(app),
                mock.call.decide_hunks(app, [True], 2),
                mock.call.editor_fingerprint(app),
                mock.call.decide_hunks(app, [False], 2, decided=1),
                mock.call.undo_decision(app, 1, 2),
                mock.call.copy_approved(app),
                mock.call.replace_editor(app, HARNESS.STALE_EDIT),
                mock.call.wait_name(
                    app, HARNESS.REVISION_PART_CHANGED_TEXT, "Text",
                    "REVISION_PART_CHANGED_UIA_TIMEOUT",
                ),
                mock.call.control_absent(
                    app, HARNESS.REVISION_ACCEPT_AUTOMATION_ID, "Button",
                    "REVISION_ACCEPT_UIA_QUERY_FAILED", "REVISION_ACCEPT_UIA_CONTRACT_MISMATCH",
                ),
                mock.call.done(app, HARNESS.REVISION_APPLIED),
                mock.call.provider.verify_chain(),
            ],
        )
        shared_evidence.validate_case(
            HARNESS.CONTRACT,
            CASE,
            {**passing_observations(), **observed},
            process_context(),
        )
        self.assertEqual(
            {key for key in HARNESS.OBSERVATION_KEYS if key.startswith("decisions_")},
            set(observed),
        )

    def test_decisions_phase_canonicalizes_dynamic_ports_in_the_clipboard(self) -> None:
        probes = mock.Mock(tcp_port=43123, udp_port=54234)
        harness, order = self.decisions_harness()
        harness.network_probes = probes
        order.copy_approved.return_value = HARNESS.fixture_source(probes).replace(
            "\r\n", "\n"
        ).replace('window.goal07 = "old";', 'window.goal07 = "new";')

        with mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK):
            observed = harness.phase_decisions(
                mock.Mock(hwnd=73), order.provider, Path(HARNESS.FIXTURE_FILE)
            )

        self.assertEqual(observed["decisions_clipboard_copied"], ONE_ACCEPTED.evidence())

    def test_a_wrong_measurement_stops_the_phase_before_its_next_step(self) -> None:
        # Accept wrote nothing: the read fails at once, before Reject could
        # time out first.
        harness, order = self.decisions_harness()
        order.editor_fingerprint.side_effect = [REVIEWED, REVIEWED]
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            self.assertRaisesRegex(runtime.HarnessFailure, "^EDITOR_ONE_ACCEPTED_UNEXPECTED$"),
        ):
            harness.phase_decisions(mock.Mock(hwnd=73), order.provider, Path(HARNESS.FIXTURE_FILE))
        self.assertEqual(order.decide_hunks.call_count, 1)
        order.copy_approved.assert_not_called()

    def test_decisions_phase_fails_when_the_changed_part_still_offers_accept(self) -> None:
        harness, order = self.decisions_harness(accept_offered=True)
        with (
            mock.patch.object(HARNESS, "fixture_fingerprint", return_value=DISK),
            self.assertRaisesRegex(runtime.HarnessFailure, "^REVISION_OFFERS_ACCEPT$"),
        ):
            harness.phase_decisions(mock.Mock(hwnd=73), order.provider, Path(HARNESS.FIXTURE_FILE))
        order.done.assert_not_called()



if __name__ == "__main__":
    unittest.main()
