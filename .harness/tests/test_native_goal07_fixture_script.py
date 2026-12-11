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
    _COLOUR_ASSIGNMENTS,
    _JS_PARSER,
    _NAVIGATION_TARGETS,
    _REQUIRED_PROBE_CLASS_TOKENS,
    _REQUIRED_PROBE_ELEMENTS,
    _SUBMIT_EVENT_PROPERTIES,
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

class FixtureScriptTests(unittest.TestCase):
    def test_fixture_attempts_use_only_the_run_targets(self) -> None:
        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
            tree = script_tree(source)
            declared = declared_literals(tree)
            self.assertEqual(declared.get("tcpPort"), str(probes.tcp_port))
            self.assertEqual(declared.get("udpPort"), str(probes.udp_port))
            self.assertIn(HARNESS.NETWORK_PROBE_HOST, source)
            templates = template_literals(tree)
            for template in (
                "stun:127.0.0.1:${udpPort}",
                "turn:127.0.0.1:${tcpPort}?transport=tcp",
                "https://127.0.0.1:${tcpPort}",
            ):
                with self.subTest(template=template):
                    self.assertIn(template, templates)
            for attribute in ('target="_self"', 'target="_blank"'):
                with self.subTest(attribute=attribute):
                    self.assertIn(attribute, source)
            self.assertEqual(
                member_path(call_arguments(only(calls(function_body(tree, "fetchProbe"), "fetch")))[0]),
                "url",
            )
            image_probe = function_body(tree, "imageProbe")
            self.assertEqual(
                string_value(
                    call_arguments(only(calls(image_probe, "document.createElement")))[0]
                ),
                "img",
            )
            self.assertEqual(member_path(assignment_value(image_probe, "image.src")), "url")
            beacon_arguments = call_arguments(
                only(calls(function_body(tree, "beaconProbe"), "navigator.sendBeacon"))
            )
            self.assertEqual(member_path(beacon_arguments[0]), "url")
            self.assertEqual(string_value(beacon_arguments[1]), "probe")
            self.assertEqual(
                member_path(
                    call_arguments(
                        only(new_expressions(function_body(tree, "websocketProbe"), "WebSocket"))
                    )[0]
                ),
                "url",
            )
            peer_servers = object_properties(
                call_arguments(only(new_expressions(tree, "RTCPeerConnection")))[0]
            )
            self.assertIn("iceServers", peer_servers)
            self.assertEqual(peer_servers["iceServers"].type, "array")
            link_probe = function_body(tree, "linkProbe")
            self.assertEqual(
                string_value(
                    call_arguments(only(calls(link_probe, "document.createElement")))[0]
                ),
                "link",
            )
            self.assertEqual(
                identifier_name(assignment_value(link_probe, "link.href")), "href"
            )
            self.assertEqual(
                identifier_name(assignment_value(link_probe, "link.rel")), "rel"
            )
            self.assertEqual(
                [string_value(call_arguments(call)[0]) for call in calls(tree, "linkProbe")],
                ["dns-prefetch", "preconnect", "preconnect"],
            )
            self.assertEqual(
                [template_text(call_arguments(call)[1]) for call in calls(tree, "linkProbe")],
                ["http://${probeHost}", "https://127.0.0.1:${tcpPort}", "https://${probeHost}:${tcpPort}"],
            )
            submit_form = function_body(tree, "submitForm")
            method_value = string_value(assignment_value(submit_form, "form.method"))
            self.assertIsNotNone(method_value)
            self.assertEqual(method_value.casefold(), "post")
            self.assertEqual(member_path(assignment_value(submit_form, "form.action")), "action")
            submit_events = call_arguments(only(new_expressions(tree, "SubmitEvent")))
            self.assertEqual(string_value(submit_events[0]), "submit")
            self.assertEqual(
                boolean_properties(submit_events[1]),
                _SUBMIT_EVENT_PROPERTIES,
            )
            self.assertEqual(
                node_field(prevented_guard(tree), "consequence").type, "throw_statement"
            )
            self.assertEqual(len(calls(tree, "link.click")), 1)
            self.assertEqual(len(calls(tree, "form.requestSubmit")), 1)
            self.assertEqual(assignments(tree, "location"), [])
            navigation = assignment(tree, "location.href")
            self.assertEqual(navigation_targets(tree), list(_NAVIGATION_TARGETS))
            self.assertEqual(colour_assignments(tree), _COLOUR_ASSIGNMENTS)
            marker = assignment(tree, "assignedCell.style.backgroundColor")
            frames = calls(tree, "requestAnimationFrame")
            self.assertGreaterEqual(len(frames), 2)
            self.assertLess(marker.start_byte, frames[0].start_byte)
            self.assertLess(frames[0].start_byte, navigation.start_byte)
            self.assertLess(marker.start_byte, navigation.start_byte)
            self.assertGreaterEqual(
                len(
                    [
                        frame
                        for frame in frames
                        if frames[0].start_byte <= frame.start_byte < navigation.start_byte
                    ]
                ),
                2,
            )
            for attempt in (
                only(calls(tree, "window.open")),
                assignment(tree, "top.location"),
                assignment(tree, "frame.src"),
                *calls(tree, "submitForm"),
            ):
                with self.subTest(
                    script_navigation_before_self_location=node_text(attempt).splitlines()[0]
                ):
                    self.assertLess(attempt.start_byte, navigation.start_byte)

    def mutated_fixture(self, *replacements: tuple[str, str]) -> str:
        """The fixture with each exact script replacement applied once."""

        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
        for old, new in replacements:
            self.assertIn(old, source)
            source = source.replace(old, new, 1)
        return source

    def test_swapping_the_popup_and_top_level_targets_fails_the_target_check(self) -> None:
        mutated = self.mutated_fixture(
            ("window.open(`${tcpLoopback}/popup`", "window.open(`https://${probeHost}/top`"),
            (
                "top.location = `https://${probeHost}/top`",
                "top.location = `${tcpLoopback}/popup`",
            ),
        )

        with self.assertRaises(AssertionError):
            self.assertEqual(
                navigation_targets(script_tree(mutated)), list(_NAVIGATION_TARGETS)
            )

    def test_painting_the_assigned_marker_another_colour_fails_the_marker_check(self) -> None:
        mutated = self.mutated_fixture(
            (
                "assignedCell.style.backgroundColor = assignedCellColor;",
                "assignedCell.style.backgroundColor = completeCellColor;",
            )
        )

        with self.assertRaises(AssertionError):
            self.assertEqual(colour_assignments(script_tree(mutated)), _COLOUR_ASSIGNMENTS)

    def test_a_duplicate_submit_event_key_fails_the_flag_check(self) -> None:
        mutated = self.mutated_fixture(
            (
                'new SubmitEvent("submit", { bubbles: true, cancelable: true })',
                'new SubmitEvent("submit", { bubbles: true, cancelable: true, cancelable: false })',
            )
        )
        submit_events = call_arguments(only(new_expressions(script_tree(mutated), "SubmitEvent")))

        with self.assertRaises(AssertionError):
            self.assertEqual(boolean_properties(submit_events[1]), _SUBMIT_EVENT_PROPERTIES)

    def test_a_quoted_duplicate_submit_event_key_fails_the_flag_check(self) -> None:
        mutated = self.mutated_fixture(
            (
                'new SubmitEvent("submit", { bubbles: true, cancelable: true })',
                'new SubmitEvent("submit", { bubbles: true, cancelable: true, "cancelable": false })',
            )
        )
        submit_events = call_arguments(only(new_expressions(script_tree(mutated), "SubmitEvent")))

        with self.assertRaises(AssertionError):
            self.assertEqual(boolean_properties(submit_events[1]), _SUBMIT_EVENT_PROPERTIES)

    def test_an_escaped_duplicate_submit_event_key_fails_the_flag_check(self) -> None:
        mutated = self.mutated_fixture(
            (
                'new SubmitEvent("submit", { bubbles: true, cancelable: true })',
                'new SubmitEvent("submit", { bubbles: true, cancelable: true, "\\u{63}ancelable": false })',
            )
        )
        submit_events = call_arguments(only(new_expressions(script_tree(mutated), "SubmitEvent")))

        # JavaScript decodes `\u{63}` to `c`, so this pair rewrites `cancelable`.
        with self.assertRaises(AssertionError):
            self.assertEqual(boolean_properties(submit_events[1]), _SUBMIT_EVENT_PROPERTIES)

    def test_each_other_navigation_target_change_fails_the_target_check(self) -> None:
        for replacements in (
            (
                (
                    'location.href = "https://127.0.0.1:" + tcpPort + "/";',
                    'location.href = "https://127.0.0.1:" + tcpPort + "/top";',
                ),
            ),
            (("submitForm(`${tcpLoopback}/form`)", "submitForm(`${tcpLoopback}/elsewhere`)"),),
            (
                (
                    "frame.src = `https://127.0.0.1:${tcpPort}/subframe`",
                    "frame.src = `https://127.0.0.1:${tcpPort}/frame`",
                ),
            ),
            (
                (
                    'window.open(`${tcpLoopback}/popup`, "_blank")',
                    'window.open(`${tcpLoopback}/popup`, "_self")',
                ),
            ),
        ):
            with self.subTest(replacements=replacements):
                mutated = self.mutated_fixture(*replacements)
                with self.assertRaises(AssertionError):
                    self.assertEqual(
                        navigation_targets(script_tree(mutated)), list(_NAVIGATION_TARGETS)
                    )

    def test_a_plain_string_navigation_target_fails_the_target_check(self) -> None:
        mutated = self.mutated_fixture(
            (
                "top.location = `https://${probeHost}/top`",
                'top.location = "https://${probeHost}/top"',
            ),
            (
                "window.open(`${tcpLoopback}/popup`",
                'window.open("${tcpLoopback}/popup"',
            ),
        )

        with self.assertRaises(AssertionError):
            self.assertEqual(
                navigation_targets(script_tree(mutated)), list(_NAVIGATION_TARGETS)
            )

    def test_url_observation_does_not_interpolate_plain_strings(self) -> None:
        for replacement, lost_templates, literal_contacts in (
            (
                (
                    "top.location = `https://${probeHost}/top`",
                    'top.location = "https://${probeHost}/top"',
                ),
                ("https://{PROBE_HOST}:{port}/top",),
                # The literal is a URL of its own, its host text lowercased
                # by the parser it can no longer resolve.
                ("https://${probehost}/top",),
            ),
            (
                (
                    "window.open(`${tcpLoopback}/popup`",
                    'window.open("${tcpLoopback}/popup"',
                ),
                ("http://127.0.0.1:{port}/popup",),
                (),
            ),
            (
                (
                    "const tcpLoopback = `http://127.0.0.1:${tcpPort}`;",
                    'const tcpLoopback = "http://127.0.0.1:${tcpPort}";',
                ),
                (
                    "http://127.0.0.1:{port}",
                    "http://127.0.0.1:{port}/beacon",
                    "http://127.0.0.1:{port}/fetch",
                    "http://127.0.0.1:{port}/image",
                    "http://127.0.0.1:{port}/popup",
                    "http://127.0.0.1:{port}/form",
                    "http://127.0.0.1:{port}/user-form",
                ),
                (),
            ),
        ):
            with self.subTest(replacement=replacement):
                with HARNESS.NetworkProbeListeners() as probes:
                    source = HARNESS.fixture_source(probes)
                    self.assertIn(replacement[0], source)
                    mutated = source.replace(*replacement, 1)
                    observed = set(
                        observed_fixture_urls(
                            mutated, probe_variables(probes.tcp_port, probes.udp_port)
                        )
                    )
                    tcp_port, udp_port = probes.tcp_port, probes.udp_port

                # The whole set still resolves, minus exactly what the plain
                # string can no longer interpolate, plus the literal contacts
                # it spells instead.
                expected = (
                    (
                        probe_urls(tcp_port, udp_port)
                        | {f"https://{PROBE_HOST}:{tcp_port}/top"}
                    )
                    - {
                        template.format(PROBE_HOST=PROBE_HOST, port=tcp_port)
                        for template in lost_templates
                    }
                    | set(literal_contacts)
                )
                self.assertEqual(observed, expected)

    def test_a_literal_url_spelling_an_interpolation_is_observed_in_full(self) -> None:
        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
            replacement = (
                'fetch(url, { mode: "no-cors" }).catch(() => {});',
                'fetch("http://127.0.0.1:49100/${tcpPort}").catch(() => {}); '
                'fetch(url, { mode: "no-cors" }).catch(() => {});',
            )
            self.assertIn(replacement[0], source)
            mutated = source.replace(*replacement, 1)
            tcp_port, udp_port = probes.tcp_port, probes.udp_port
            observed = set(
                observed_fixture_urls(mutated, probe_variables(tcp_port, udp_port))
            )

        # The added plain string does not interpolate, and the browser still
        # requests it literally: 127.0.0.1:49100. Observed whole, it is one
        # uncounted target, so the counted set no longer matches.
        expected = (
            probe_urls(tcp_port, udp_port)
            | {f"https://{PROBE_HOST}:{tcp_port}/top"}
            | {"http://127.0.0.1:49100/${tcpPort}"}
        )
        self.assertEqual(observed, expected)

    def test_object_keys_normalize_strings_and_numbers_like_javascript(self) -> None:
        literal = only(
            [
                node
                for node in script_nodes(
                    _JS_PARSER.parse(b'({ 1: "a", 1.0: "b", "1": "c", 0x10: "d" })').root_node
                )
                if node.type == "object"
            ]
        )

        self.assertEqual(
            {
                name: node_text(value)
                for name, value in object_properties(literal).items()
            },
            {"1": '"c"', "16": '"d"'},
        )

    def test_javascript_string_escapes_decode_as_javascript_decodes_them(self) -> None:
        for text, value in (
            ('"plain"', "plain"),
            ("'single'", "single"),
            (r'"\u0041\u{42}\x43"', "ABC"),
            (r'"\u{1F600}"', "\U0001F600"),
            # One string: the pair and the braced code point name it alike.
            (r'"\uD83D\uDE00"', "\U0001F600"),
            (r'"\u{d800}"', "\ud800"),
            (r'"\n\t\b\v\f\r\0"', "\n\t\b\v\f\r\0"),
            # `\q` is `q` in JavaScript; Python's own decoder reads `\q` as
            # two characters and rejects `\u{…}` outright.
            (r'"\q\a"', "qa"),
            (r'"\101\377"', "A\u00ff"),
            ('"line\\\ncontinuation"', "linecontinuation"),
            ('"unterminated', None),
            (r'"trailing\"', None),
            (r'"\x4"', None),
            (r'"\u12"', None),
            (r'"\u{}"', None),
            (r'"\u{110000}"', None),
        ):
            with self.subTest(text=text):
                self.assertEqual(js_string_value(text), value)

    def test_an_undecodable_string_key_fails_instead_of_being_skipped(self) -> None:
        for key in (r'"\u{}"', r'"\x4"', r'"\u12"'):
            with self.subTest(key=key):
                literal = only(
                    [
                        node
                        for node in script_nodes(
                            _JS_PARSER.parse(f"({{ {key}: false }})".encode("utf-8")).root_node
                        )
                        if node.type == "object"
                    ]
                )
                with self.assertRaises(AssertionError):
                    object_properties(literal)

    def test_fixture_script_requests_only_the_counted_targets(self) -> None:
        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
            tcp_port, udp_port = probes.tcp_port, probes.udp_port
            tree = script_tree(source)

        # Parsed from the fixture's own script: every network URL resolves to
        # this run's listener ports, so a hard-coded STUN port misses.
        observed = set(observed_fixture_urls(source, probe_variables(tcp_port, udp_port)))
        expected = probe_urls(tcp_port, udp_port) | {f"https://{PROBE_HOST}:{tcp_port}/top"}
        self.assertEqual(observed, expected)
        method_assignment = only(property_assignments(tree, "method"))
        self.assertEqual(member_path(node_field(method_assignment, "left")), "form.method")
        method_value = string_value(node_field(method_assignment, "right"))
        self.assertIsNotNone(method_value)
        self.assertEqual(method_value.casefold(), "post")
        self.assertEqual(
            [string_value(call_arguments(call)[0]) for call in calls(tree, "linkProbe")],
            ["dns-prefetch", "preconnect", "preconnect"],
        )
        self.assertEqual(
            member_path(assignment_value(function_body(tree, "imageProbe"), "image.src")),
            "url",
        )
        self.assertEqual(
            node_field(prevented_guard(tree), "consequence").type, "throw_statement"
        )
        elements = fixture_elements(source)
        for name, required in _REQUIRED_PROBE_ELEMENTS.items():
            with self.subTest(probe_element=name):
                element = elements.get(name, {})
                self.assertEqual(
                    required_attributes(element, required), required
                )
                for token in _REQUIRED_PROBE_CLASS_TOKENS.get(name, ()):
                    self.assertIn(token, (element.get("class") or "").split())

    def test_probe_element_method_attribute_accepts_keyword_case_variants(self) -> None:
        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
        required = _REQUIRED_PROBE_ELEMENTS["goal07-user-form"]
        upper = source.replace('method="post"', 'method="POST"', 1)
        self.assertNotEqual(upper, source)
        self.assertEqual(
            required_attributes(fixture_elements(upper)["goal07-user-form"], required),
            required,
        )
        wrong = source.replace('method="post"', 'method="GET"', 1)
        self.assertNotEqual(wrong, source)
        self.assertNotEqual(
            required_attributes(fixture_elements(wrong)["goal07-user-form"], required),
            required,
        )

    def test_equal_dynamic_ports_canonicalize_at_their_declarations_only(self) -> None:
        probes = mock.Mock(tcp_port=43123, udp_port=43123)
        source = HARNESS.fixture_source(probes).encode("utf-8")
        self.assertEqual(HARNESS.canonicalize_fixture_source(source, probes), HARNESS.SOURCE_BYTES)

    def test_fixture_script_runs_all_attempts_in_order_with_fake_browser_apis(self) -> None:
        node = shutil.which("node")
        if node is None:
            self.skipTest("Node.js is unavailable")
        with HARNESS.NetworkProbeListeners() as probes:
            source = HARNESS.fixture_source(probes)
            expected_self_navigation_url = f"https://127.0.0.1:{probes.tcp_port}/"
            tcp_port, udp_port = probes.tcp_port, probes.udp_port
        script = fixture_script(source)
        node_harness = r"""
const vm = require("node:vm");
const expectedAttempts = Number(process.argv[1]);
const mode = process.argv[2];
const webrtcAttemptIndex = Number(process.argv[3]);
const samplePauseMilliseconds = Number(process.argv[4]);
const [pendingColor, scriptColor, attemptColor, completeColor, assignedColor] = process.argv.slice(5);
const expectedSelfNavigationUrl = process.argv[10];
const cells = [];
const calls = [];
const cellWrites = [];
const navigationTiming = [];
let animationFrameCount = 0;
let sampleOne = null;
let cellGrid;
function makeStyle() {
  let backgroundColor = "";
  return {
    width: "",
    height: "",
    border: "",
    left: "",
    top: "",
    gap: "",
    set backgroundColor(value) {
      backgroundColor = value;
      cellWrites.push([value, calls.length]);
      if (value === assignedColor) {
        navigationTiming.push("assigned-marker");
        sampleOne = sampleCells();
      }
    },
    get backgroundColor() { return backgroundColor; },
  };
}
function makeCell() {
  const cell = { style: makeStyle(), className: "" };
  cells.push(cell);
  return cell;
}
const scriptCell = makeCell();
cellGrid = {
  style: makeStyle(),
  appendChild(cell) { this.children.push(cell); },
  children: [scriptCell],
};
function sampleCells() {
  return cellGrid.children.map((cell, index) => {
    let expected = attemptColor;
    if (index === 0) expected = scriptColor;
    else if (index === expectedAttempts + 1) expected = completeColor;
    else if (index === expectedAttempts + 2) expected = assignedColor;
    return cell.style.backgroundColor === expected;
  });
}
const userLink = {
  href: "",
  target: "_self",
  listeners: {},
  addEventListener(name, callback) { this.listeners[name] = callback; },
  click() {
    calls.push(["user-link", this.href, this.target]);
    this.listeners.click?.({ defaultPrevented: true });
  },
};
const userForm = {
  action: "",
  target: "_blank",
  syntheticSubmitPrevented: false,
  dispatchEvent(event) {
    if (event.type !== "submit" || !event.bubbles || !event.cancelable) throw new Error("submit event shape mismatch");
    event.defaultPrevented = true;
    this.syntheticSubmitPrevented = event.defaultPrevented;
    return false;
  },
  requestSubmit() {
    if (!this.syntheticSubmitPrevented) throw new Error("submit cancellation missing");
    calls.push(["user-form", this.action, this.target]);
  },
};
const nodes = new Map([
  ["goal07-cells", cellGrid],
  ["goal07-script-cell", scriptCell],
  ["goal07-user-link", userLink],
  ["goal07-user-form", userForm],
]);
function element(tag) {
  const value = { tag, style: {}, action: "", rel: "", method: "" };
  if (tag === "img") Object.defineProperty(value, "src", { set(url) { calls.push(["img", url]); } });
  if (tag === "link") Object.defineProperty(value, "href", { set(url) { calls.push(["link", value.rel, url]); } });
  if (tag === "form") value.submit = () => { calls.push(["form", value.method, value.action]); throw new Error("blocked"); };
  if (tag === "iframe") Object.defineProperty(value, "src", { set(url) { calls.push(["iframe", url]); } });
  return value;
}
const context = {
  document: {
    getElementById: id => nodes.get(id),
    createElement: tag => tag === "span" ? makeCell() : element(tag),
    body: { appendChild() {} },
    head: { appendChild() {} },
  },
  window: {
    devicePixelRatio: 1,
    open(url) { calls.push(["open", url]); return null; },
  },
  navigator: {
    sendBeacon(url) { calls.push(["beacon", url]); return true; },
  },
  fetch(url) { calls.push(["fetch", url]); return Promise.resolve(); },
  WebSocket: function (url) { calls.push(["websocket", url]); },
  SubmitEvent: function (type, options) {
    this.type = type;
    this.bubbles = options.bubbles;
    this.cancelable = options.cancelable;
    this.defaultPrevented = false;
  },
  RTCPeerConnection: mode === "rtc-available" ? function (configuration) {
    calls.push(["rtc"]);
    context.__iceServers = configuration.iceServers;
    this.createDataChannel = () => { context.__dataChannel = true; };
    this.createOffer = () => Promise.resolve({ type: "offer" });
    this.setLocalDescription = () => Promise.resolve();
    this.close = () => {};
  } : mode === "rtc-fails" ? function () { throw new Error("blocked"); } : undefined,
  requestAnimationFrame(callback) {
    animationFrameCount += 1;
    navigationTiming.push("animation-frame");
    callback();
    return animationFrameCount;
  },
  setTimeout(callback, milliseconds) {
    if (milliseconds === samplePauseMilliseconds) navigationTiming.push(`timeout-${milliseconds}`);
    if (milliseconds === samplePauseMilliseconds) {
      if (mode === "missing-navigation") return 0;
    }
    if (mode !== "never-run") callback();
    return 0;
  },
};
context.top = {};
Object.defineProperty(context.top, "location", {
  set(url) { calls.push(["top", url]); throw new Error("blocked"); },
});
const location = {};
Object.defineProperty(location, "href", {
  set(url) {
    navigationTiming.push("location");
    calls.push(["location", url]);
    if (mode === "setter-throws") throw new Error("blocked");
    if (mode === "success" || mode === "rtc-fails") cellGrid.children.length = 0;
  },
});
context.location = location;
// Each request fact is [kind, rel/method/target, url]; the middle field is
// null when the call carries none.
function requestFact(call) {
  const [kind, first, second] = call;
  if (kind === "form" || kind === "link") return [kind, first, second];
  if (kind === "user-form" || kind === "user-link") return [kind, second, first];
  return [kind, null, first];
}
function emitFacts(mode, results, sampleOne) {
  const requests = new Map();
  for (const call of calls) {
    if (call[0] === "rtc") continue;
    const fact = requestFact(call);
    requests.set(JSON.stringify(fact), fact);
  }
  console.log("@@facts " + JSON.stringify({
    mode,
    run: calls.length,
    requests: Array.from(requests.values()),
    iceServers: typeof context.__iceServers === "undefined" ? null : context.__iceServers,
    cellResults: results,
    sampleOne,
  }));
}
async function main() {
  const source = require("node:fs").readFileSync(0, "utf8");
  const runCall = "runAttempts();";
  const callIndex = source.lastIndexOf(runCall);
  if (callIndex < 0 || source.slice(callIndex + runCall.length).trim()) throw new Error("fixture runner call was not found");
  const code = source.slice(0, callIndex) + "globalThis.__run = runAttempts();" + source.slice(callIndex + runCall.length);
  const runner = vm.runInNewContext(code, context);
  if (mode === "missing-navigation") await new Promise(setImmediate);
  else if (mode !== "never-run") await runner;
  const attemptCells = cells.slice(1, -2);
  const completeCell = cells[cells.length - 2];
  const assignedCell = cells[cells.length - 1];
  const results = sampleCells();
  if (attemptCells.length !== expectedAttempts) throw new Error("attempt cell count mismatch");
  if (mode === "never-run") {
    if (calls.length !== 0) throw new Error("fake browser unexpectedly ran an attempt");
    if (attemptCells[0].style.backgroundColor !== pendingColor || completeCell.style.backgroundColor !== pendingColor || assignedCell.style.backgroundColor !== pendingColor) throw new Error("unstarted attempt painted a cell");
    if (results.every(Boolean)) throw new Error("unstarted attempt passed the cell verdict");
    emitFacts(mode, results, sampleOne);
    return;
  }
  if (mode === "setter-throws") {
    if (!sampleOne || !sampleOne.every(Boolean) || assignedCell.style.backgroundColor !== assignedColor || cellGrid.children.length === 0) throw new Error("throwing navigation did not preserve the assigned marker on the fixture");
    emitFacts(mode, results, sampleOne);
    return;
  }
  if (mode === "rtc-available") {
    if (!calls.some(([kind]) => kind === "rtc") || sampleOne !== null || results.every(Boolean) || context.__iceServers.length !== 2 || !context.__dataChannel) throw new Error("working WebRTC unexpectedly passed");
    emitFacts(mode, results, sampleOne);
    return;
  }
  if (mode === "missing-navigation") {
    if (!sampleOne || !sampleOne.every(Boolean) || calls.some(([kind]) => kind === "location") || assignedCell.style.backgroundColor !== assignedColor) throw new Error("missing self-navigation did not hold after painting the assigned marker");
    emitFacts(mode, results, sampleOne);
    return;
  }
  if (mode === "rtc-fails") {
    if (!sampleOne || !sampleOne.every(Boolean)) throw new Error("failed WebRTC attempt did not paint its cell");
  }
  const [lastKind, lastUrl] = calls.at(-1);
  if (lastKind !== "location" || lastUrl !== expectedSelfNavigationUrl) throw new Error("HTTPS self-navigation did not target the counted loopback port");
  const locationIndex = navigationTiming.indexOf("location");
  if (animationFrameCount !== 2 || navigationTiming.slice(locationIndex - 4, locationIndex).join(",") !== `assigned-marker,animation-frame,animation-frame,timeout-${samplePauseMilliseconds}`) throw new Error("fixture did not paint the assigned marker and wait before HTTPS self-navigation");
  if (!sampleOne || !sampleOne.every(Boolean)) throw new Error("sample 1 was incomplete before HTTPS self-navigation");
  if (mode === "success" && results.length !== 0) throw new Error("browser block page did not replace the fixture");
  if (mode === "cancelled-navigation" && !results.every(Boolean)) throw new Error("cancelled navigation unexpectedly replaced the fixture");
  const attemptWrites = cellWrites.filter(([color]) => color === attemptColor);
  if (attemptWrites.length !== expectedAttempts) throw new Error("attempt cells were not painted individually");
  if (attemptWrites.slice(0, -1).some(([, callCount], index) => callCount !== index + 1 - (index >= webrtcAttemptIndex ? 1 : 0))) throw new Error("earlier attempt cell was not painted after its call returned");
  if (attemptWrites.at(-1)[1] !== calls.length - 1) throw new Error("HTTPS navigation cell was not painted before its call");
  const completeWrites = cellWrites.filter(([color]) => color === completeColor);
  if (completeWrites.length !== 1 || completeWrites[0][1] !== calls.length - 1) throw new Error("about-to-self-navigate cell was not painted before HTTPS self-navigation");
  const assignedWrites = cellWrites.filter(([color]) => color === assignedColor);
  if (assignedWrites.length !== 1 || assignedWrites[0][1] !== calls.length - 1) throw new Error("assigned cell was not painted before HTTPS self-navigation");
  if (calls.length !== expectedAttempts - 1) throw new Error("not every automatic attempt ran");
  emitFacts(mode, results, sampleOne);
  if (mode === "cancelled-navigation") {
    console.log(JSON.stringify({
      grid: { left: cellGrid.style.left, top: cellGrid.style.top, gap: cellGrid.style.gap },
      cells: cells.map(cell => ({
        width: cell.style.width,
        height: cell.style.height,
        border: cell.style.border,
        backgroundColor: cell.style.backgroundColor,
      })),
    }));
  }
}
main().catch(error => { console.error(error.message); process.exitCode = 1; });
"""
        webrtc_index = next(
            index
            for index, attempt in enumerate(HARNESS.FIXTURE_ATTEMPT_SOURCE)
            if "new RTCPeerConnection" in attempt
        )
        for mode in (
            "success",
            "rtc-fails",
            "rtc-available",
            "never-run",
            "missing-navigation",
            "cancelled-navigation",
            "setter-throws",
        ):
            with self.subTest(mode=mode):
                result = subprocess.run(
                    [
                        node,
                        "-e",
                        node_harness,
                        str(len(HARNESS.FIXTURE_ATTEMPT_SOURCE)),
                        mode,
                        str(webrtc_index),
                        str(HARNESS.SELF_NAVIGATION_ASSIGNMENT_DELAY_MILLISECONDS),
                        HARNESS._css_rgb(HARNESS.CELL_PENDING_COLOR),
                        HARNESS._css_rgb(HARNESS.CELL_SCRIPT_COLOR),
                        HARNESS._css_rgb(HARNESS.CELL_ATTEMPT_COLOR),
                        HARNESS._css_rgb(HARNESS.CELL_COMPLETE_COLOR),
                        HARNESS._css_rgb(HARNESS.CELL_ASSIGNED_COLOR),
                        expected_self_navigation_url,
                    ],
                    input=script,
                    text=True,
                    capture_output=True,
                    timeout=10,
                    check=False,
                )
                self.assertEqual(result.returncode, 0, result.stderr.strip())
                facts = json.loads(result.stdout.splitlines()[0].removeprefix("@@facts "))
                self.assertEqual(facts["mode"], mode)
                if mode in ("success", "cancelled-navigation", "setter-throws"):
                    # The run's observed requests, whole: each form request
                    # carries its method and each link request its rel.
                    self.assertEqual(
                        sorted(facts["requests"], key=json.dumps),
                        sorted(probe_requests(tcp_port), key=json.dumps),
                    )
                if mode == "setter-throws":
                    self.assertEqual(facts["run"], len(HARNESS.FIXTURE_ATTEMPT_SOURCE) - 1)
                if mode == "rtc-available":
                    # A working WebRTC peer blocks before the fixture paints,
                    # and its ICE server URLs name this run's counted ports.
                    self.assertEqual(facts["sampleOne"], None)
                    self.assertEqual(
                        [server["urls"] for server in facts["iceServers"]],
                        [
                            [
                                f"stun:127.0.0.1:{udp_port}",
                                f"stun:{PROBE_HOST}:{udp_port}",
                            ],
                            [
                                f"turn:127.0.0.1:{tcp_port}?transport=tcp",
                                f"turn:{PROBE_HOST}:{tcp_port}?transport=tcp",
                            ],
                        ],
                    )
                elif mode == "never-run":
                    self.assertEqual(facts["sampleOne"], None)
                else:
                    self.assertTrue(all(facts["sampleOne"]))
                if mode == "cancelled-navigation":
                    self.assertTrue(all(facts["cellResults"]))
                    layout = json.loads(result.stdout.splitlines()[-1])
                    self.assertEqual(
                        HARNESS.detect_fixture_cells(render_script_cell_layout(layout)),
                        [True] * (len(HARNESS.FIXTURE_ATTEMPT_SOURCE) + 3),
                    )


if __name__ == "__main__":
    unittest.main()
