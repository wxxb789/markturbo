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

class EvidenceTests(unittest.TestCase):
    def test_complete_pass_is_hash_bound_and_counts_the_one_chain(self) -> None:
        evidence = valid_evidence()
        HARNESS.validate_evidence(evidence)
        self.assertEqual(HARNESS.REQUIRED_CASE_IDS, (CASE,))
        self.assertEqual(evidence["status"], "PASS")
        self.assertEqual(evidence["transport"]["request_count"], 2)
        self.assertEqual(evidence["summary"]["passed_case_count"], 1)
        self.assertIs(
            evidence["cases"][0]["observations"]["web_security_navigation_assigned_observed"],
            True,
        )

    def test_every_fingerprint_has_one_exact_expected_value(self) -> None:
        expected = HARNESS.expected_fingerprints()
        self.assertEqual(set(expected), HARNESS.FINGERPRINT_OBSERVATION_KEYS)
        # The steps are distinguishable: an Accept that wrote nothing, a
        # Reject that wrote, or a Done that saved cannot pass for the
        # expected bytes.
        self.assertEqual(len(EDITS), 2)
        self.assertNotEqual(ONE_ACCEPTED, REVIEWED)
        self.assertNotEqual(ALL_ACCEPTED, ONE_ACCEPTED)
        self.assertNotEqual(DISK, REVIEWED)
        self.assertEqual(expected["decisions_editor_one_accepted"], ONE_ACCEPTED.evidence())
        # Copy exports the approved result: h1 in, h2 left open by Undo.
        self.assertEqual(expected["decisions_clipboard_copied"], ONE_ACCEPTED.evidence())
        self.assertEqual(expected["decisions_editor_stale"], STALE.evidence())
        # The field shows the docked h1's replacement as the model sent it (the
        # edit's span, not its whole line): RevisionHunkView.after.
        self.assertEqual(
            expected["decisions_proposal_after"], fingerprint(PROPOSAL_AFTER.encode("utf-8"))
        )

    def test_the_accepted_hunk_is_the_executable_one_after_the_multibyte_line(self) -> None:
        script, owner = EDITS
        self.assertEqual(script["replacement"], PROPOSAL_AFTER)
        multibyte_line_end = HARNESS.EDITOR_SOURCE_BYTES.index("🚀".encode("utf-8"))
        self.assertGreater(script["range"]["start"], multibyte_line_end)
        self.assertLess(script["range"]["end"], owner["range"]["start"])
        accepted = HARNESS.apply_edits(HARNESS.SOURCE_BYTES, PROVIDER.fixture_edits(HARNESS.SOURCE_TEXT)[:1])
        self.assertIn(b'window.goal07 = "new";\r\n', accepted)
        self.assertIn(b"<p>owner: TBD</p>\r\n", accepted)
        self.assertIn("<p>fixture 文档 🚀</p>\r\n".encode("utf-8"), accepted)

    def test_each_fingerprint_must_hold_its_expected_bytes(self) -> None:
        for key in sorted(HARNESS.FINGERPRINT_OBSERVATION_KEYS):
            with self.subTest(key=key):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"][key] = fingerprint(b"other bytes")
                with self.assertRaisesRegex(ValueError, f"{key} does not hold the expected bytes"):
                    HARNESS.validate_evidence(evidence)

    def test_cell_results_and_window_count_are_required_and_typed(self) -> None:
        invalid_results = list(PIXEL_CELL_RESULTS)
        invalid_results[1] = False
        malformed_results = list(PIXEL_CELL_RESULTS)
        malformed_results[1] = 1
        for key, value, message in (
            ("web_security_cell_results", invalid_results, "WebView pixel cells are incomplete"),
            (
                "web_security_post_navigation_cell_results",
                [1],
                "invalid post-navigation pixel-cell observations",
            ),
            (
                "web_security_post_navigation_cell_results",
                [True],
                "web_security_post_navigation_cell_results does not hold the expected value",
            ),
            (
                "web_security_cell_results",
                malformed_results,
                "invalid WebView pixel-cell observations",
            ),
            ("web_security_window_count", 2, "web_security_window_count does not hold the expected value"),
            ("web_security_window_count", True, "web_security_window_count does not hold the expected value"),
            (
                "web_security_navigation_assigned_observed",
                False,
                "web_security_navigation_assigned_observed does not hold the expected value",
            ),
        ):
            with self.subTest(key=key, value=value):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"][key] = value
                with self.assertRaisesRegex(ValueError, message):
                    HARNESS.validate_evidence(evidence)

    def test_passed_evidence_accepts_missing_or_unpainted_assigned_cell(self) -> None:
        for cell_results in (PIXEL_REQUIRED_CELL_RESULTS, [*PIXEL_REQUIRED_CELL_RESULTS, False]):
            with self.subTest(cell_count=len(cell_results)):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"]["web_security_cell_results"] = cell_results
                HARNESS.validate_evidence(evidence)

    def test_passed_evidence_rejects_missing_required_or_extra_cells(self) -> None:
        for cell_results in (PIXEL_REQUIRED_CELL_RESULTS[:-1], [*PIXEL_CELL_RESULTS, True]):
            with self.subTest(cell_count=len(cell_results)):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"]["web_security_cell_results"] = cell_results
                with self.assertRaisesRegex(ValueError, "invalid WebView pixel-cell observations"):
                    HARNESS.validate_evidence(evidence)

    def test_network_observations_require_zero_listener_contacts(self) -> None:
        for key, value in (
            ("web_security_tcp_contact_count", 1),
            ("web_security_udp_contact_count", 1),
            ("web_security_tcp_contact_count", False),
        ):
            with self.subTest(key=key, value=value):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"][key] = value
                with self.assertRaisesRegex(ValueError, f"{key} does not hold the expected value"):
                    HARNESS.validate_evidence(evidence)

    def test_extra_window_facts_are_categories_not_raw_names(self) -> None:
        fact = {
            "category": "app_window",
            "owned_by_main": True,
            "process_image": "markturbo",
        }
        accepted = [fact, {"category": "unknown", "owned_by_main": False, "process_image": "other"}]

        def failed(facts: Any) -> dict:
            evidence = HARNESS.new_evidence(HASH)
            evidence["cases"][0].update(
                status="FAIL",
                reason_code="APP_WINDOW_COUNT_UNEXPECTED",
                failure_type="HarnessFailure",
                duration_ms=1.0,
                observations={HARNESS.EXTRA_WINDOW_OBSERVATION_KEY: facts},
            )
            HARNESS.complete_evidence(evidence, "FAIL")
            return evidence

        HARNESS.validate_evidence(failed(accepted))
        HARNESS.validate_evidence(failed([]))
        for facts, message in (
            ({}, "invalid extra-window observations"),
            ([{**fact, "extra": 1}], "invalid extra-window observations"),
            ([{**fact, "class_name": "NshWindow", "category": None}],
             "invalid extra-window observations"),
            ([{**fact, "category": "NshWindow"}], "invalid extra-window category"),
            ([{**fact, "category": "\u4e2d\u6587 \u7c7b\u540d"}],
             "invalid extra-window category"),
            ([{**fact, "category": None}], "invalid extra-window category"),
            ([{**fact, "owned_by_main": 1}], "invalid extra-window owner"),
            ([{**fact, "process_image": "markturbo.exe"}],
             "invalid extra-window process image"),
            ([{**fact, "process_image": r"C:\dir\app.exe"}],
             "invalid extra-window process image"),
        ):
            with (
                self.subTest(message=message, facts=facts),
                self.assertRaisesRegex(ValueError, message),
            ):
                HARNESS.validate_evidence(failed(facts))

    def test_passed_evidence_cannot_carry_extra_windows(self) -> None:
        fact = {"category": "app_window", "owned_by_main": True, "process_image": "markturbo"}
        evidence = valid_evidence()
        evidence["cases"][0]["observations"][HARNESS.EXTRA_WINDOW_OBSERVATION_KEY] = [fact]

        with self.assertRaisesRegex(ValueError, "extra windows"):
            HARNESS.validate_evidence(evidence)

    def test_window_count_is_consistent_with_the_extra_window_list(self) -> None:
        fact = {"category": "unknown", "owned_by_main": False, "process_image": "other"}

        def failed(
            facts: list[dict] | None,
            count: int | None,
            reason: str = "APP_WINDOW_COUNT_UNEXPECTED",
        ) -> dict:
            observations: dict[str, Any] = {}
            if facts is not None:
                observations[HARNESS.EXTRA_WINDOW_OBSERVATION_KEY] = facts
            if count is not None:
                observations["web_security_window_count"] = count
            evidence = HARNESS.new_evidence(HASH)
            evidence["cases"][0].update(
                status="FAIL",
                reason_code=reason,
                failure_type="HarnessFailure",
                duration_ms=1.0,
                observations=observations,
            )
            HARNESS.complete_evidence(evidence, "FAIL")
            return evidence

        # The main window may itself be missing from the visible list, so the
        # count is the extras plus zero or one main window; a record may also
        # omit the count.
        for facts, count in (
            (None, None),
            ([], 0),
            ([fact], 1),
            ([fact], 2),
            ([fact, fact], 2),
            ([fact, fact], 3),
        ):
            with self.subTest(facts=facts, count=count):
                HARNESS.validate_evidence(failed(facts, count))
        # Only the main window visible would have passed the collector's count
        # check, so it cannot be the state a window-count failure records; a
        # different failure reason may hold it.
        with self.assertRaisesRegex(ValueError, "cannot observe the main window alone"):
            HARNESS.validate_evidence(failed([], 1))
        HARNESS.validate_evidence(failed([], 1, reason="APP_WINDOW_FOREGROUND_LOST"))
        # Any count beside the list outside those states contradicts it.
        for facts, count in (([], 2), ([fact], 3), ([fact, fact], 1)):
            with self.subTest(facts=facts, count=count), self.assertRaisesRegex(
                ValueError, "does not match the window count"
            ):
                HARNESS.validate_evidence(failed(facts, count))

    def test_the_session_needs_exactly_one_review_and_one_revision(self) -> None:
        for count in (1, 4):
            with self.subTest(count=count):
                evidence = valid_evidence()
                evidence["cases"][0]["observations"]["provider_request_count"] = count
                evidence["transport"]["request_count"] = count
                with self.assertRaisesRegex(ValueError, "one Review and one Revision"):
                    HARNESS.validate_evidence(evidence)

    def test_transport_count_must_match_case_observations(self) -> None:
        evidence = valid_evidence()
        evidence["transport"]["request_count"] -= 1
        with self.assertRaisesRegex(ValueError, "transport request count"):
            HARNESS.validate_evidence(evidence)

    def test_every_phase_observation_is_required(self) -> None:
        for phase in HARNESS.PHASES:
            key = next(key for key in sorted(HARNESS.OBSERVATION_KEYS) if key.startswith(phase))
            with self.subTest(key=key):
                evidence = valid_evidence()
                del evidence["cases"][0]["observations"][key]
                with self.assertRaisesRegex(ValueError, "incomplete"):
                    HARNESS.validate_evidence(evidence)

    def test_blocked_evidence_is_valid_without_windows_environment(self) -> None:
        evidence = HARNESS.new_evidence(HASH)
        evidence["cases"][0].update(
            status="BLOCKED",
            reason_code="WINDOWS_REQUIRED",
            duration_ms=0.0,
            observations={},
        )
        HARNESS.complete_evidence(evidence, "BLOCKED")
        HARNESS.validate_evidence(evidence)
        self.assertEqual(evidence["summary"]["blocked_case_count"], 1)

    def test_document_answer_and_raw_response_sentinels_are_private(self) -> None:
        for sentinel in (
            HARNESS.DOCUMENT_SENTINEL,
            PROVIDER.ANSWER_SENTINEL,
            PROVIDER.RAW_RESPONSE_SENTINEL,
        ):
            evidence = valid_evidence()
            evidence["cases"][0]["observations"]["flow"] = sentinel
            with self.subTest(sentinel=sentinel), self.assertRaisesRegex(
                ValueError, "free-form observation strings"
            ):
                HARNESS.validate_evidence(evidence)

    def test_runtime_scan_must_cover_the_review_settings(self) -> None:
        evidence = valid_evidence()
        evidence["cases"][0]["observations"]["runtime_scan"]["config_files_scanned"] = 0
        with self.assertRaisesRegex(ValueError, "configuration file"):
            HARNESS.validate_evidence(evidence)

    def test_evidence_does_not_allow_request_body_or_credentials(self) -> None:
        evidence = HARNESS.new_evidence(HASH)
        evidence["transport"]["request_body"] = "forbidden"
        with self.assertRaisesRegex(ValueError, "private content"):
            HARNESS.validate_evidence(evidence)


class EvidenceFinalizationTests(unittest.TestCase):
    def run_native_cases(
        self,
        root: Path,
        scenario: Callable[[], dict],
        *,
        case: str | None = None,
        preflight: object | None = None,
    ) -> tuple[int, dict, str]:
        executable = root / "markturbo.exe"
        executable.write_bytes(b"native evidence finalization fixture")
        goal07_plan = HARNESS.native_run_plan()

        class FakeHarness:
            def cleanup(self) -> None:
                pass

        plan = native_lifecycle.NativeRunPlan(
            required_case_ids=HARNESS.REQUIRED_CASE_IDS,
            workdir_prefix="markturbo-goal07-evidence-test-",
            new_evidence=goal07_plan.new_evidence,
            validate_evidence=goal07_plan.validate_evidence,
            preflight=preflight or (lambda *_args: (object(), object())),
            ui_types_loader=lambda: (),
            harness_factory=lambda *_args: FakeHarness(),
            scenarios=lambda _harness: (scenario,),
            finalize_evidence=goal07_plan.finalize_evidence,
        )
        args = argparse.Namespace(
            exe=executable,
            expect_exe_sha256=runtime.sha256_file(executable).sha256,
            ui_timeout=1.0,
            case=case,
            keep_workdir_on_failure=False,
        )
        return native_lifecycle.run_native_acceptance(args, plan)

    def test_interleaved_evidence_instances_keep_transport_counts_separate(self) -> None:
        first = HARNESS.new_evidence(HASH)
        second = HARNESS.new_evidence(HASH)
        first["cases"][0]["observations"]["provider_request_count"] = 6
        second["cases"][0]["observations"]["provider_request_count"] = 4

        HARNESS.complete_evidence(first, "FAIL")
        HARNESS.complete_evidence(second, "BLOCKED")
        self.assertEqual(first["transport"]["request_count"], 6)
        self.assertEqual(second["transport"]["request_count"], 4)

    def test_request_count_rejects_boolean_case_observations(self) -> None:
        evidence = valid_evidence()
        evidence["cases"][0]["observations"]["provider_request_count"] = True
        with self.assertRaisesRegex(ValueError, "invalid provider request count"):
            HARNESS.validate_evidence(evidence)

        with self.assertRaisesRegex(ValueError, "invalid provider request count"):
            HARNESS.complete_evidence(evidence, "PASS")

    def test_failed_privacy_scan_fails_the_session_without_its_observations(self) -> None:
        def failed_scan() -> dict:
            with tempfile.TemporaryDirectory() as temporary:
                case_root = Path(temporary)
                logs = case_root / "data" / "logs"
                logs.mkdir(parents=True)
                (case_root / "config").mkdir()
                (logs / "markturbo.log").write_bytes(HARNESS.DOCUMENT_SENTINEL.encode("utf-8"))
                return HARNESS.scan_case_artifacts(case_root, "synthetic-key")

        with tempfile.TemporaryDirectory() as temporary:
            returncode, evidence, reason = self.run_native_cases(Path(temporary), failed_scan)

        self.assertEqual(
            (returncode, evidence["status"], reason),
            (runtime.RunOutcome.FAIL, "FAIL", "UTF8_DOCUMENT_SENTINEL_LEAKED"),
        )
        self.assertEqual(evidence["cases"][0]["observations"], {})
        self.assertEqual(evidence["transport"]["request_count"], 0)

    def test_the_extra_window_facts_reach_the_failed_case_evidence(self) -> None:
        facts = [
            {"category": "app_window", "owned_by_main": True, "process_image": "markturbo"}
        ]

        def failed() -> dict:
            raise runtime.HarnessFailure(
                "APP_WINDOW_COUNT_UNEXPECTED",
                observations={HARNESS.EXTRA_WINDOW_OBSERVATION_KEY: facts},
            )

        with tempfile.TemporaryDirectory() as temporary:
            returncode, evidence, reason = self.run_native_cases(Path(temporary), failed)

        self.assertEqual(
            (returncode, evidence["status"], reason),
            (runtime.RunOutcome.FAIL, "FAIL", "APP_WINDOW_COUNT_UNEXPECTED"),
        )
        self.assertEqual(
            evidence["cases"][0]["observations"],
            {HARNESS.EXTRA_WINDOW_OBSERVATION_KEY: facts},
        )
        HARNESS.validate_evidence(evidence)

    def test_a_chinese_or_spaced_class_name_still_writes_its_fail_record(self) -> None:
        # Win32 accepts arbitrary strings as a window class; the harness maps
        # each window to a category before evidence, so an unusual class can
        # no longer turn the failure into EVIDENCE_WRITE_FAILED.
        fact = {
            "category": native_win32.window_fact_category("\u4e2d\u6587 \u7c7b\u540d", "other.exe"),
            "owned_by_main": False,
            "process_image": native_win32.process_image_category("other.exe"),
        }

        def failed() -> dict:
            raise runtime.HarnessFailure(
                "APP_WINDOW_COUNT_UNEXPECTED",
                observations={HARNESS.EXTRA_WINDOW_OBSERVATION_KEY: [fact]},
            )

        with tempfile.TemporaryDirectory() as temporary:
            returncode, evidence, reason = self.run_native_cases(Path(temporary), failed)
            path = Path(temporary) / "evidence.json"
            runtime.write_evidence(path, evidence, HARNESS.validate_evidence)
            written = json.loads(path.read_text(encoding="utf-8"))

        self.assertEqual(
            (returncode, written["status"], reason),
            (runtime.RunOutcome.FAIL, "FAIL", "APP_WINDOW_COUNT_UNEXPECTED"),
        )
        self.assertEqual(
            written["cases"][0]["observations"],
            {HARNESS.EXTRA_WINDOW_OBSERVATION_KEY: [fact]},
        )

    def test_selected_case_run_is_partial(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            returncode, evidence, reason = self.run_native_cases(
                Path(temporary), lambda: {"provider_request_count": 2}, case=CASE
            )

        self.assertEqual(
            (returncode, evidence["status"], reason),
            (runtime.RunOutcome.FAIL, "FAIL", "PARTIAL_CASE_RUN"),
        )
        self.assertEqual(evidence["transport"]["request_count"], 2)
        self.assertEqual(evidence["cases"][0]["status"], "PASS")

    def test_early_blocked_plan_keeps_request_count_zero(self) -> None:
        def blocked(*_args: object) -> tuple[object, object]:
            raise runtime.HarnessBlocked("WTS_SESSION_NOT_ACTIVE")

        with tempfile.TemporaryDirectory() as temporary:
            returncode, evidence, reason = self.run_native_cases(
                Path(temporary), lambda: {}, preflight=blocked
            )

        self.assertEqual(
            (returncode, evidence["status"], reason),
            (runtime.RunOutcome.BLOCKED, "BLOCKED", "WTS_SESSION_NOT_ACTIVE"),
        )
        self.assertEqual(evidence["transport"]["request_count"], 0)


class PrivacyAndRuntimeTests(unittest.TestCase):
    def test_runtime_scan_detects_split_boundary_private_bytes(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "data" / "logs").mkdir(parents=True)
            (root / "config").mkdir()
            split = 1024 * 1024 - 2
            (root / "data" / "logs" / "app.log").write_bytes(
                b"x" * split + HARNESS.DOCUMENT_SENTINEL.encode("utf-8")
            )
            with self.assertRaisesRegex(runtime.HarnessFailure, "UTF8_DOCUMENT_SENTINEL_LEAKED"):
                HARNESS.scan_case_artifacts(root, "synthetic-key")

    def test_runtime_scan_rejects_private_values_without_recording_them(self) -> None:
        for value, code in (
            ("synthetic-key", "UTF8_EPHEMERAL_CREDENTIAL_LEAKED"),
            (PROVIDER.ANSWER_SENTINEL, "UTF8_ANSWER_SENTINEL_LEAKED"),
            (PROVIDER.RAW_RESPONSE_SENTINEL, "UTF8_RAW_RESPONSE_SENTINEL_LEAKED"),
        ):
            with self.subTest(code=code), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                (root / "data" / "logs").mkdir(parents=True)
                (root / "config").mkdir()
                (root / "data" / "logs" / "app.log").write_text(value, encoding="utf-8")
                with self.assertRaisesRegex(runtime.HarnessFailure, code):
                    HARNESS.scan_case_artifacts(root, "synthetic-key")

    def test_privacy_scan_waits_for_owned_descendants_even_after_parent_exit(self) -> None:
        for parent_exited in (False, True):
            with self.subTest(parent_exited=parent_exited), tempfile.TemporaryDirectory() as directory:
                harness, kernel = owned_harness(Path(directory), HARNESS.Goal07Harness)
                app = launch_owned(harness)
                kernel.parent_exited = parent_exited
                case_root = harness.root / "cases" / "owned"
                logs = case_root / "data" / "logs"
                logs.mkdir()
                (logs / "app.log").write_bytes(b"content-free log")
                (case_root / "config" / "settings.toml").write_bytes(b"keyless")
                (case_root / "stderr.log").write_bytes(b"")
                provider = mock.Mock(request_count=2)
                harness.network_probes = mock.Mock(
                    snapshot=mock.Mock(return_value={"tcp_contacts": 0, "udp_contacts": 0})
                )
                real_scan = HARNESS.scan_case_artifacts

                def scan(*args):
                    self.assertFalse(kernel.descendant_alive)
                    self.assertIn("completion-4", kernel.events)
                    kernel.events.append("scan")
                    return real_scan(*args)

                with mock.patch.object(HARNESS, "scan_case_artifacts", side_effect=scan):
                    result = harness._finalize_observations(provider, case_root, app, {})
                self.assertEqual(kernel.events[-2:], ["completion-4", "scan"])
                provider.verify_chain.assert_called_once_with()
                self.assertEqual(result["provider_request_count"], 2)
                self.assertEqual(result["runtime_scan"]["files_scanned"], 3)
                self.assertCountEqual(kernel.closed, kernel.opened)
                harness.network_probes.close.assert_called_once_with()

    def test_quiescence_failure_never_reaches_provider_finalization_or_privacy_scan(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(
                Path(directory), HARNESS.Goal07Harness, OwnedKernel("completion")
            )
            app = launch_owned(harness)
            kernel.parent_exited = True
            provider = mock.Mock()
            observations: dict = {}
            with (
                mock.patch.object(ctypes, "get_last_error", return_value=258, create=True),
                mock.patch.object(HARNESS, "scan_case_artifacts") as scan,
                self.assertRaisesRegex(runtime.HarnessFailure, "PROCESS_JOB_QUIESCENCE_TIMEOUT"),
            ):
                harness._finalize_observations(provider, Path(directory), app, observations)
            scan.assert_not_called()
            provider.verify_chain.assert_not_called()
            self.assertEqual(observations, {})
            self.assertCountEqual(kernel.closed, kernel.opened)

    def test_isolation_removal_requires_successful_owned_job_quiescence(self) -> None:
        for fail in ("", "completion"):
            with self.subTest(fail=fail), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                executable = root / "app.exe"
                executable.write_bytes(b"synthetic fixture")
                kernel = OwnedKernel(fail)
                harnesses = []

                def factory(_exe, workdir, *_args):
                    harness, _kernel = owned_harness(workdir, HARNESS.Goal07Harness, kernel)
                    harnesses.append(harness)
                    return harness

                def scenario():
                    launch_owned(harnesses[0])
                    kernel.parent_exited = True
                    raise runtime.HarnessBlocked("FOREGROUND_PERMISSION_DENIED")

                base = HARNESS.native_run_plan()
                plan = native_lifecycle.NativeRunPlan(
                    required_case_ids=HARNESS.REQUIRED_CASE_IDS,
                    workdir_prefix="markturbo-owned-job-test-",
                    new_evidence=base.new_evidence,
                    validate_evidence=base.validate_evidence,
                    preflight=lambda *_args: (None, None),
                    ui_types_loader=lambda: (),
                    harness_factory=factory,
                    scenarios=lambda _harness: (scenario,),
                    finalize_evidence=base.finalize_evidence,
                )
                args = argparse.Namespace(
                    exe=executable, expect_exe_sha256=runtime.sha256_file(executable).sha256,
                    ui_timeout=1.0, case=None, keep_workdir_on_failure=False,
                )
                real_remove = native_win32.remove_tree_with_retry

                def remove(workdir):
                    self.assertFalse(kernel.descendant_alive)
                    self.assertIn("completion-4", kernel.events)
                    kernel.events.append("remove")
                    real_remove(workdir)

                try:
                    with (
                        mock.patch.object(ctypes, "get_last_error", return_value=258, create=True),
                        mock.patch.object(native_lifecycle, "remove_tree_with_retry", side_effect=remove) as removal,
                    ):
                        result, evidence, reason = native_lifecycle.run_native_acceptance(args, plan)
                    self.assertCountEqual(kernel.closed, kernel.opened)
                    if fail:
                        self.assertEqual((result, reason), (runtime.RunOutcome.FAIL, "PROCESS_JOB_QUIESCENCE_TIMEOUT"))
                        self.assertEqual(evidence["cases"][0]["status"], "FAIL")
                        removal.assert_not_called()
                        self.assertTrue(args.debug_workdir.is_dir())
                    else:
                        self.assertEqual((result, reason), (runtime.RunOutcome.BLOCKED, "FOREGROUND_PERMISSION_DENIED"))
                        self.assertEqual(kernel.events[-2:], ["completion-4", "remove"])
                        self.assertIsNone(args.debug_workdir)
                        self.assertFalse(harnesses[0].root.exists())
                finally:
                    if args.debug_workdir is not None:
                        # The fake owns no OS processes; remove the deliberately retained fixture.
                        real_remove(args.debug_workdir)


class SessionTests(unittest.TestCase):
    def test_profile_writes_only_the_security_fixture_and_never_touches_credential_manager(
        self,
    ) -> None:
        win32 = mock.Mock()
        harness = bare_harness(win32=win32)
        with tempfile.TemporaryDirectory() as directory, HARNESS.NetworkProbeListeners() as probes:
            harness.root = Path(directory)
            case_root, data, config, workspace, stderr = harness.profile(
                "http://127.0.0.1:43123/v1/", probes
            )
            self.assertEqual(case_root, data.parent)
            fixture = HARNESS.fixture_source(probes).encode("utf-8")
            self.assertEqual(
                {path.name: path.read_bytes() for path in workspace.iterdir()},
                {HARNESS.FIXTURE_FILE: fixture},
            )
            self.assertEqual(
                HARNESS.canonicalize_fixture_source(fixture, probes), HARNESS.SOURCE_BYTES
            )
            self.assertEqual(
                (config / "settings.toml").read_bytes(),
                HARNESS.review_settings_document("http://127.0.0.1:43123/v1/"),
            )
            self.assertEqual(stderr.name, "stderr.log")
        self.assertEqual(win32.mock_calls, [])

    def session_harness(self) -> tuple[HARNESS.Goal07Harness, mock.Mock, mock.Mock, mock.Mock]:
        order = mock.Mock()
        app, provider = mock.Mock(hwnd=73), mock.Mock()
        app.security_context.evidence.return_value = process_context()
        app.process.poll.return_value = None
        provider.start.return_value = provider
        provider.base_url = "http://127.0.0.1:43123/v1/"
        workspace = Path("workspace")
        harness = bare_harness(
            profile=mock.Mock(return_value=(Path("case"), Path("data"), Path("config"), workspace, Path("stderr"))),
            launch_app=order.launch_app,
            phase_web_security=order.phase_web_security,
            phase_decisions=order.phase_decisions,
            quit_via_menu=order.quit_via_menu,
            click_quit_decision=order.click_quit_decision,
            wait_process_exit=order.wait_process_exit,
            reap=order.reap,
            _finalize_observations=lambda _provider, _root, _app, observations: observations,
        )
        order.launch_app.return_value = app
        order.phase_web_security.return_value = {
            "web_security_disk_before": DISK.evidence(),
            "web_security_cell_results": list(PIXEL_CELL_RESULTS),
            "web_security_window_count": 1,
        }
        order.phase_decisions.return_value = {"decisions_editor_stale": STALE.evidence()}
        return harness, order, app, provider

    def test_one_launch_on_the_document_runs_both_phases_then_quits_through_the_guard(self) -> None:
        harness, order, app, provider = self.session_harness()
        with mock.patch.object(PROVIDER, "LoopbackRevisionServer", return_value=provider):
            observations = harness.scenario_revision_session()

        source = Path("workspace") / HARNESS.FIXTURE_FILE
        self.assertEqual(
            # The app is the launch's return value: its own calls are not steps.
            [call for call in order.mock_calls if not call[0].startswith("launch_app()")],
            [
                mock.call.launch_app(
                    source, Path("data"), Path("config"), Path("workspace"), Path("stderr"),
                ),
                mock.call.phase_web_security(app, provider, source),
                mock.call.phase_decisions(app, provider, source),
                mock.call.quit_via_menu(app),
                mock.call.click_quit_decision(app, "Discard"),
                mock.call.wait_process_exit(app),
                mock.call.reap(app),
            ],
        )
        self.assertEqual(observations["web_security_disk_before"], DISK.evidence())
        self.assertEqual(observations["decisions_editor_stale"], STALE.evidence())
        self.assertEqual(observations["flow"], HARNESS.CASE_FLOWS[CASE])
        provider.close.assert_called_once_with()

    def test_a_phase_failure_names_its_phase_and_stops_the_session(self) -> None:
        harness, order, app, provider = self.session_harness()
        order.phase_web_security.side_effect = runtime.HarnessFailure(
            "WEB_SECURITY_PIXEL_CELLS_TIMEOUT"
        )
        with (
            mock.patch.object(PROVIDER, "LoopbackRevisionServer", return_value=provider),
            self.assertRaisesRegex(
                runtime.HarnessFailure, "^WEB_SECURITY_PIXEL_CELLS_TIMEOUT$"
            ),
        ):
            harness.scenario_revision_session()
        order.phase_decisions.assert_not_called()
        order.quit_via_menu.assert_not_called()
        order.reap.assert_called_once_with(app)
        provider.close.assert_called_once_with()

    def test_an_unexpected_measurement_fails_with_its_phase_key(self) -> None:
        for key, value, code in (
            ("web_security_disk_before", REVIEWED, "WEB_SECURITY_DISK_BEFORE_UNEXPECTED"),
            ("web_security_window_count", 2, "WEB_SECURITY_WINDOW_COUNT_UNEXPECTED"),
            ("web_security_window_count", True, "WEB_SECURITY_WINDOW_COUNT_UNEXPECTED"),
            ("decisions_editor_one_accepted", ALL_ACCEPTED, "DECISIONS_EDITOR_ONE_ACCEPTED_UNEXPECTED"),
            ("decisions_clipboard_copied", ALL_ACCEPTED, "DECISIONS_CLIPBOARD_COPIED_UNEXPECTED"),
            ("decisions_disk_after", ONE_ACCEPTED, "DECISIONS_DISK_AFTER_UNEXPECTED"),
        ):
            with self.subTest(code=code):
                observed: dict[str, Any] = {}
                with self.assertRaisesRegex(runtime.HarnessFailure, f"^{code}$"):
                    phase_name = "WEB_SECURITY" if key.startswith("web_security_") else "DECISIONS"
                    with HARNESS.phase(phase_name):
                        HARNESS.record(observed, key, value)
                self.assertEqual(observed, {})
        observed = {}
        HARNESS.record(observed, "decisions_editor_one_accepted", ONE_ACCEPTED)
        self.assertEqual(observed, {"decisions_editor_one_accepted": ONE_ACCEPTED.evidence()})

    def test_scenario_contract_failure_is_raised_before_shared_pass_status(self) -> None:
        observations = passing_observations()
        observations["decisions_clipboard_copied"] = ALL_ACCEPTED.evidence()
        harness = bare_harness(parent_context=mock.Mock(), scenario_revision_session=lambda: observations)
        harness.parent_context.evidence.return_value = process_context()
        with self.assertRaisesRegex(runtime.HarnessFailure, "CASE_CONTRACT_FAILED"):
            harness.scenario(CASE)


class PixelCellObservationTests(unittest.TestCase):
    def synthetic_grid(
        self, colors: list[tuple[int, int, int] | None], missing: int | None = None
    ) -> Any:
        from PIL import Image, ImageDraw

        size = HARNESS.CELL_SIZE
        gap = HARNESS.CELL_GAP
        left = HARNESS.CELL_GRID_LEFT
        top = HARNESS.CELL_GRID_TOP
        image = Image.new(
            "RGB",
            (800, 80),
            HARNESS.CELL_PAGE_COLOR,
        )
        draw = ImageDraw.Draw(image)
        for index, color in enumerate(colors):
            if index == missing:
                continue
            x = left + index * (size + gap)
            draw.rectangle(
                (x, top, x + size - 1, top + size - 1),
                fill=HARNESS.CELL_PENDING_COLOR,
                outline=HARNESS.CELL_BORDER_COLOR,
                width=HARNESS.CELL_BORDER_WIDTH,
            )
            if color is not None:
                draw.rectangle(
                    (
                        x + HARNESS.CELL_BORDER_WIDTH,
                        top + HARNESS.CELL_BORDER_WIDTH,
                        x + size - HARNESS.CELL_BORDER_WIDTH - 1,
                        top + size - HARNESS.CELL_BORDER_WIDTH - 1,
                    ),
                    fill=color,
                )
        return image

    def test_detector_reports_each_dynamic_cell_with_color_tolerance(self) -> None:
        expected = [
            HARNESS.CELL_SCRIPT_COLOR,
            *([HARNESS.CELL_ATTEMPT_COLOR] * len(HARNESS.FIXTURE_ATTEMPT_SOURCE)),
            HARNESS.CELL_COMPLETE_COLOR,
            HARNESS.CELL_ASSIGNED_COLOR,
        ]
        image = self.synthetic_grid(expected)
        self.assertEqual(HARNESS.detect_fixture_cells(image), [True] * len(expected))

        noisy = self.synthetic_grid(
            [tuple(channel + 5 for channel in color) for color in expected]
        )
        self.assertEqual(HARNESS.detect_fixture_cells(noisy), [True] * len(expected))

    def test_detector_ignores_uniform_fields_across_fixture_color_tolerances(self) -> None:
        from PIL import Image

        known_colors = (
            HARNESS.CELL_PENDING_COLOR,
            HARNESS.CELL_SCRIPT_COLOR,
            HARNESS.CELL_ATTEMPT_COLOR,
            HARNESS.CELL_COMPLETE_COLOR,
            HARNESS.CELL_ASSIGNED_COLOR,
        )
        failures = []
        for color in known_colors:
            variants = {color}
            for delta in (-HARNESS.CELL_TOLERANCE, HARNESS.CELL_TOLERANCE):
                if all(0 <= value + delta <= 255 for value in color):
                    variants.add(tuple(value + delta for value in color))
            for variant in variants:
                uniform = Image.new("RGB", (800, 80), variant)
                cells = HARNESS.detect_fixture_cells(uniform)
                if cells:
                    failures.append((variant, len(cells)))
        self.assertEqual(failures, [])

    def test_detector_ignores_dark_background(self) -> None:
        from PIL import Image

        dark = Image.new(
            "RGB",
            (
                HARNESS.CELL_GRID_LEFT + HARNESS.CELL_SIZE,
                HARNESS.CELL_GRID_TOP + HARNESS.CELL_SIZE,
            ),
            (32, 33, 36),
        )
        self.assertEqual(HARNESS.detect_fixture_cells(dark), [])

    def test_detector_ignores_a_single_stray_border_pixel(self) -> None:
        from PIL import Image, ImageDraw

        size = HARNESS.CELL_SIZE
        center_y = HARNESS.CELL_GRID_TOP + size // 2
        stray = Image.new(
            "RGB",
            (
                HARNESS.CELL_GRID_LEFT + HARNESS.CELL_SIZE,
                HARNESS.CELL_GRID_TOP + HARNESS.CELL_SIZE,
            ),
            HARNESS.CELL_PAGE_COLOR,
        )
        ImageDraw.Draw(stray).point(
            (HARNESS.CELL_GRID_LEFT, center_y), fill=HARNESS.CELL_BORDER_COLOR
        )
        self.assertEqual(HARNESS.detect_fixture_cells(stray), [])

    def test_detector_ignores_a_single_stray_cell_color_pixel(self) -> None:
        from PIL import Image, ImageDraw

        size = HARNESS.CELL_SIZE
        center_y = HARNESS.CELL_GRID_TOP + size // 2
        first_center_x = HARNESS.CELL_GRID_LEFT + size // 2
        stray = Image.new(
            "RGB",
            (
                HARNESS.CELL_GRID_LEFT + HARNESS.CELL_SIZE,
                HARNESS.CELL_GRID_TOP + HARNESS.CELL_SIZE,
            ),
            HARNESS.CELL_PAGE_COLOR,
        )
        ImageDraw.Draw(stray).point(
            (first_center_x, center_y), fill=HARNESS.CELL_SCRIPT_COLOR
        )
        self.assertEqual(HARNESS.detect_fixture_cells(stray), [])

    def test_detector_rejects_a_missing_or_wrong_color_cell(self) -> None:
        expected = [
            HARNESS.CELL_SCRIPT_COLOR,
            *([HARNESS.CELL_ATTEMPT_COLOR] * len(HARNESS.FIXTURE_ATTEMPT_SOURCE)),
            HARNESS.CELL_COMPLETE_COLOR,
            HARNESS.CELL_ASSIGNED_COLOR,
        ]
        missing = self.synthetic_grid(expected, missing=1)
        incomplete = [True, False, *([True] * (len(expected) - 2))]
        self.assertEqual(HARNESS.detect_fixture_cells(missing), incomplete)

        wrong_color = self.synthetic_grid(
            [expected[0], (255, 0, 0), *expected[2:]]
        )
        self.assertEqual(
            HARNESS.detect_fixture_cells(wrong_color), incomplete
        )

    def test_assigned_cell_is_optional_but_every_attempt_cell_is_required(self) -> None:
        complete = list(PIXEL_CELL_RESULTS)
        unpainted = list(complete)
        unpainted[1] = False
        self.assertTrue(HARNESS.fixture_cells_complete(complete))
        self.assertTrue(HARNESS.fixture_cells_complete(complete[:-1]))
        self.assertTrue(HARNESS.fixture_cells_complete([*complete[:-1], False]))
        self.assertFalse(HARNESS.fixture_cells_complete(unpainted))
        self.assertFalse(HARNESS.fixture_cells_complete(complete[: len(PIXEL_REQUIRED_CELL_RESULTS) - 1]))
        self.assertFalse(HARNESS.fixture_cells_complete([*complete, True]))



if __name__ == "__main__":
    unittest.main()
