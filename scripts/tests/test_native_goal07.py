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
from collections.abc import Iterator
from html.parser import HTMLParser
from pathlib import Path
from typing import Any, Callable
from urllib.parse import urlsplit
from unittest import mock

import tree_sitter_javascript
from tree_sitter import Language, Node, Parser

from scripts.markturbo_tools.native import goal07 as HARNESS
from scripts.markturbo_tools.native import goal07_provider as PROVIDER
from scripts.markturbo_tools.native import (
    app as native_app,
    evidence as shared_evidence,
    lifecycle as native_lifecycle,
    runtime,
    win32 as native_win32,
)

from ._native_support import (
    GOAL07_PIXEL_CELL_RESULTS as PIXEL_CELL_RESULTS,
    GOAL07_REQUIRED_CELL_RESULTS as PIXEL_REQUIRED_CELL_RESULTS,
    HASH,
    OwnedKernel,
    fingerprint,
    goal07_evidence as valid_evidence,
    goal07_observations as passing_observations,
    launch_owned,
    owned_harness,
    process_context,
    require_no_plaintext_credentials,
)

CASE = HARNESS.CASE_REVISION_SESSION
EDITS = PROVIDER.fixture_edits(HARNESS.EDITOR_SOURCE_TEXT)
REVIEWED = runtime.fingerprint_bytes(HARNESS.EDITOR_SOURCE_BYTES)
ONE_ACCEPTED = runtime.fingerprint_bytes(HARNESS.apply_edits(HARNESS.EDITOR_SOURCE_BYTES, EDITS[:1]))
ALL_ACCEPTED = runtime.fingerprint_bytes(HARNESS.apply_edits(HARNESS.EDITOR_SOURCE_BYTES, EDITS))
DISK = runtime.fingerprint_bytes(HARNESS.SOURCE_BYTES)
STALE = runtime.fingerprint_text(HARNESS.STALE_EDIT)
PROPOSAL_AFTER = 'goal07 = "new"'


def credential_target(endpoint: str) -> str:
    return shared_evidence.credential_target(endpoint, "openai-responses")


class _FixtureDocument(HTMLParser):
    """The fixture's parsed facts: its one script block and every element that
    carries an id, with its attributes."""

    def __init__(self) -> None:
        super().__init__(convert_charrefs=False)
        self.scripts: list[str] = []
        self.elements: dict[str, dict[str, str | None]] = {}
        self._script: list[str] | None = None

    def handle_starttag(self, tag: str, attributes: list[tuple[str, str | None]]) -> None:
        values = dict(attributes)
        if values.get("id") is not None:
            self.elements[values["id"]] = {"tag": tag, **values}
        if tag == "script":
            if self._script is not None:
                raise AssertionError("the fixture has more than one script block")
            self._script = []

    def handle_endtag(self, tag: str) -> None:
        if tag == "script" and self._script is not None:
            self.scripts.append("".join(self._script))
            self._script = None

    def handle_data(self, data: str) -> None:
        if self._script is not None:
            self._script.append(data)


def fixture_script(source: str) -> str:
    parser = _FixtureDocument()
    parser.feed(source)
    parser.close()
    assert len(parser.scripts) == 1, "the fixture carries exactly one script block"
    return parser.scripts[0]


def fixture_elements(source: str) -> dict[str, dict[str, str | None]]:
    """The fixture's elements that carry an id, with their parsed attributes."""

    parser = _FixtureDocument()
    parser.feed(source)
    parser.close()
    return parser.elements


_REQUIRED_PROBE_ELEMENTS: dict[str, dict[str, str]] = {
    "goal07-cells": {"tag": "div"},
    "goal07-script-cell": {"tag": "span"},
    "goal07-user-link": {"tag": "a", "target": "_self"},
    "goal07-user-form": {"tag": "form", "method": "post", "target": "_blank"},
}
_REQUIRED_PROBE_CLASS_TOKENS: dict[str, tuple[str, ...]] = {
    "goal07-user-link": ("goal07-hidden",),
    "goal07-user-form": ("goal07-hidden",),
}

# The fixture script's navigation targets, colour markers and submit-event
# flags as the parsed checks bind each operation to its exact value, so an
# operation that swaps or changes its target fails instead of staying put.
_NAVIGATION_TARGETS: tuple[tuple[str, ...], ...] = (
    ("window.open", "${tcpLoopback}/popup", "_blank"),
    ("top.location", "https://${probeHost}/top"),
    ("frame.src", "https://127.0.0.1:${tcpPort}/subframe"),
    ("submitForm", "${tcpLoopback}/form"),
    ("submitForm", "${tcpHostname}/form"),
    ("location.href", '"https://127.0.0.1:" + tcpPort + "/"'),
)
_COLOUR_ASSIGNMENTS = {
    "cell.style.backgroundColor": "pendingCellColor",
    "scriptCell.style.backgroundColor": "scriptCellColor",
    "attemptCells[index].style.backgroundColor": "attemptCellColor",
    "attemptCells[finalIndex].style.backgroundColor": "attemptCellColor",
    "aboutToNavigateCell.style.backgroundColor": "completeCellColor",
    "assignedCell.style.backgroundColor": "assignedCellColor",
}
_SUBMIT_EVENT_PROPERTIES = {"bubbles": True, "cancelable": True}


def required_attributes(
    element: dict[str, str | None], required: dict[str, str]
) -> dict[str, str | None]:
    """The required attributes of one probe element, with `method` case-folded."""

    return {
        attribute: (
            (element.get(attribute) or "").casefold()
            if attribute == "method"
            else element.get(attribute)
        )
        for attribute in required
    }


# Each pattern with whether the string it matches interpolates: backticks are
# template literals, quotes are plain strings that stay literal.
_URL_CANDIDATES = (
    (re.compile(r"`((?:\\.|[^`\\])*)`"), True),
    (re.compile(r'"((?:\\.|[^"\\\r\n])*)"'), False),
    (re.compile(r"'((?:\\.|[^'\\\r\n])*)'"), False),
)
_DECLARATION = re.compile(
    r"(?:const|let|var)\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*([^;\r\n]+);"
)
_CONCATENATION = re.compile(
    r'"([^"\r\n]*)"\s*\+\s*([A-Za-z_][A-Za-z0-9_]*)\s*\+\s*"([^"\r\n]*)"'
)
_TEMPLATE_REFERENCE = re.compile(r"\$\{([A-Za-z_][A-Za-z0-9_.]*)\}")
_NETWORK_SCHEME = re.compile(r"^(?:https?|wss?|stun|turn):")


# The test's own Node harness text never ships inside the HTML fixture.
_NODE_HARNESS_MARKER = 'const vm = require("node:vm");'

_JS_PARSER = Parser(Language(tree_sitter_javascript.language()))


def script_tree(source: str) -> Node:
    """The fixture's script block, parsed as an ECMAScript program."""

    return _JS_PARSER.parse(fixture_script(source).encode("utf-8")).root_node


def script_nodes(node: Node) -> Iterator[Node]:
    """Every node of one parsed script, parents before children."""

    yield node
    for child in node.children:
        yield from script_nodes(child)


def node_text(node: Node) -> str:
    """One parsed node's exact source text."""

    return node.text.decode("utf-8")


def node_field(node: Node, name: str) -> Node:
    """One named field of a parsed node."""

    field = node.child_by_field_name(name)
    assert field is not None, f"{node.type} has no {name!r} field"
    return field


def only(nodes: list[Node]) -> Node:
    """The one node in a list of parsed matches."""

    assert len(nodes) == 1, f"expected one node, found {len(nodes)}"
    return nodes[0]


def member_path(node: Node | None) -> str | None:
    """A plain dotted access path such as `link.rel`, or None."""

    if node is None:
        return None
    if node.type == "identifier":
        return node_text(node)
    if node.type == "this":
        return "this"
    if node.type != "member_expression" or any(
        child.type == "optional_chain" for child in node.children
    ):
        return None
    attribute = node.child_by_field_name("property")
    if attribute is None or attribute.type != "property_identifier":
        return None
    prefix = member_path(node.child_by_field_name("object"))
    return None if prefix is None else f"{prefix}.{node_text(attribute)}"


def identifier_name(node: Node | None) -> str | None:
    """The name of an identifier node, or None for any other expression."""

    return node_text(node) if node is not None and node.type == "identifier" else None


def function_body(root_node: Node, name: str) -> Node:
    """The body block of the one function declaration with this name."""

    return node_field(
        only(
            [
                node
                for node in script_nodes(root_node)
                if node.type == "function_declaration"
                and node_text(node_field(node, "name")) == name
            ]
        ),
        "body",
    )


def assignments(root_node: Node, path: str) -> list[Node]:
    """Every assignment whose left-hand side is exactly this path."""

    return [
        node
        for node in script_nodes(root_node)
        if node.type == "assignment_expression"
        and member_path(node.child_by_field_name("left")) == path
    ]


def assignment(root_node: Node, path: str) -> Node:
    """The one assignment to this path."""

    return only(assignments(root_node, path))


def assignment_value(root_node: Node, path: str) -> Node:
    """The right-hand side of the one assignment to this path."""

    return node_field(assignment(root_node, path), "right")


def property_assignments(root_node: Node, name: str) -> list[Node]:
    """Every assignment to a member with this property name."""

    return [
        node
        for node in script_nodes(root_node)
        if node.type == "assignment_expression"
        and (member_path(node.child_by_field_name("left")) or "").endswith(f".{name}")
    ]


def calls(root_node: Node, path: str) -> list[Node]:
    """Every call of this plain path."""

    return [
        node
        for node in script_nodes(root_node)
        if node.type == "call_expression"
        and member_path(node.child_by_field_name("function")) == path
    ]


def call_arguments(node: Node) -> list[Node]:
    """The argument nodes of one call or constructor expression."""

    arguments = node.child_by_field_name("arguments")
    return [] if arguments is None else list(arguments.named_children)


def new_expressions(root_node: Node, constructor: str) -> list[Node]:
    """Every `new constructor(…)` expression."""

    return [
        node
        for node in script_nodes(root_node)
        if node.type == "new_expression"
        and node_text(node.child_by_field_name("constructor")) == constructor
    ]


# JavaScript's escape sequences, as the ECMAScript grammar defines them: the
# simple escapes, `\xXX`, `\uXXXX`, `\u{…}`, the annex-B octal and identity
# escapes, and a line continuation. Python's `ast.literal_eval` decodes a
# different language: it rejects `\u{…}` and reads `\q` as two characters.
_JS_SIMPLE_ESCAPES = {
    "b": "\b",
    "f": "\f",
    "n": "\n",
    "r": "\r",
    "t": "\t",
    "v": "\v",
    "\\": "\\",
    "'": "'",
    '"': '"',
}
_JS_LINE_TERMINATORS = "\n\r\u2028\u2029"
_HEX_DIGITS = "0123456789abcdefABCDEF"
_OCTAL_DIGITS = "01234567"


def js_text_from_code_units(code_units: list[int]) -> str:
    """One UTF-16 code unit sequence as text, a surrogate pair joined the way
    JavaScript joins it, so `\\uD83D\\uDE00` and `\\u{1F600}` name one string."""

    text: list[str] = []
    index = 0
    while index < len(code_units):
        unit = code_units[index]
        following = code_units[index + 1] if index + 1 < len(code_units) else None
        if 0xD800 <= unit <= 0xDBFF and following is not None and 0xDC00 <= following <= 0xDFFF:
            text.append(chr(0x10000 + ((unit - 0xD800) << 10) + (following - 0xDC00)))
            index += 2
            continue
        text.append(chr(unit))
        index += 1
    return "".join(text)


def js_string_value(text: str) -> str | None:
    """One JavaScript string literal's decoded value, or None when the text is
    not a decodable string literal."""

    if len(text) < 2 or text[0] not in ("'", '"') or text[-1] != text[0]:
        return None
    code_units: list[int] = []
    index = 1
    end = len(text) - 1
    while index < end:
        character = text[index]
        index += 1
        if character != "\\":
            code_units.append(ord(character))
            continue
        if index >= end:
            # A trailing backslash escapes the closing quote, not a character.
            return None
        escape = text[index]
        index += 1
        if escape in _JS_SIMPLE_ESCAPES:
            code_units.append(ord(_JS_SIMPLE_ESCAPES[escape]))
        elif escape == "\r":
            if text[index] == "\n":
                index += 1
        elif escape in _JS_LINE_TERMINATORS:
            continue
        elif escape in _OCTAL_DIGITS:
            # `\0` is NUL; longer runs are the annex-B octal escape, which
            # stops before it would exceed one byte.
            octal = escape
            while (
                len(octal) < 3
                and text[index] in _OCTAL_DIGITS
                and int(octal + text[index], 8) <= 0xFF
            ):
                octal += text[index]
                index += 1
            code_units.append(int(octal, 8))
        elif escape in "89":
            # Annex B reads a lone `\8`/`\9` as the digit itself.
            code_units.append(ord(escape))
        elif escape == "x":
            digits = text[index : index + 2]
            if len(digits) != 2 or any(digit not in _HEX_DIGITS for digit in digits):
                return None
            code_units.append(int(digits, 16))
            index += 2
        elif escape == "u":
            if text[index] == "{":
                closing = text.find("}", index, end)
                digits = "" if closing < 0 else text[index + 1 : closing]
                if (
                    closing < 0
                    or not digits
                    or any(digit not in _HEX_DIGITS for digit in digits)
                    or int(digits, 16) > 0x10FFFF
                ):
                    return None
                code_units.append(int(digits, 16))
                index = closing + 1
            else:
                digits = text[index : index + 4]
                if len(digits) != 4 or any(digit not in _HEX_DIGITS for digit in digits):
                    return None
                code_units.append(int(digits, 16))
                index += 4
        else:
            # A NonEscapeCharacter: `\q` is `q`.
            code_units.append(ord(escape))
    return js_text_from_code_units(code_units)


def string_value(node: Node | None) -> str | None:
    """The value of a plain string literal node, or None for any other node or
    an undecodable literal."""

    if node is None or node.type != "string":
        return None
    return js_string_value(node_text(node))


def template_text(node: Node | None) -> str | None:
    """One template literal, with each substitution written as `${name}`."""

    if node is None or node.type != "template_string":
        return None
    rendered = ""
    for child in node.children:
        if child.type == "string_fragment":
            rendered += node_text(child)
        elif child.type == "template_substitution":
            inner = child.named_children[0] if child.named_children else None
            name = member_path(inner)
            if name is None:
                return None
            rendered += "${" + name + "}"
    return rendered


def template_literals(root_node: Node) -> set[str]:
    """Every template literal rendered with its substitutions."""

    rendered = {
        template_text(node)
        for node in script_nodes(root_node)
        if node.type == "template_string"
    }
    return {text for text in rendered if text is not None}


def declared_literals(root_node: Node) -> dict[str, str]:
    """Every `const name = "…"` declaration as name → value."""

    declared: dict[str, str] = {}
    for node in script_nodes(root_node):
        if node.type != "variable_declarator":
            continue
        name = node.child_by_field_name("name")
        if name is None or name.type != "identifier":
            continue
        value = string_value(node.child_by_field_name("value"))
        if value is not None:
            declared.setdefault(node_text(name), value)
    return declared


def object_key_text(key: Node) -> str | None:
    """One object-literal key as JavaScript names it: a string's decoded value,
    an identifier's text, or a number's canonical decimal form, so `1`, `1.0`
    and `0x1` are the one key JavaScript makes them.

    A string key is decoded with JavaScript's escapes; one this decoder refuses
    fails the check rather than being dropped, since JavaScript still names a
    checked property with it.
    """

    if key.type == "property_identifier":
        return node_text(key)
    if key.type == "string":
        value = string_value(key)
        if value is None:
            raise AssertionError(f"undecodable object-literal key {node_text(key)!r}")
        return value
    if key.type != "number":
        return None
    text = node_text(key)
    try:
        value = float(text) if any(marker in text.lower() for marker in ".e") else int(text, 0)
    except ValueError:
        return None
    if isinstance(value, float) and not value.is_integer():
        return repr(value).replace("e-0", "e-").replace("e+0", "e+")
    return str(int(value))


def object_properties(node: Node) -> dict[str, Node]:
    """The plain `key: value` pairs of one object literal, a repeated key
    holding the last value JavaScript would keep, its keys normalized as
    JavaScript names them."""

    properties: dict[str, Node] = {}
    if node.type != "object":
        return properties
    for pair in node.named_children:
        if pair.type != "pair":
            continue
        key = pair.child_by_field_name("key")
        value = pair.child_by_field_name("value")
        if key is None or value is None:
            continue
        name = object_key_text(key)
        if name is None:
            continue
        properties[name] = value
    return properties


def boolean_properties(node: Node) -> dict[str, bool]:
    """The `key: true|false` pairs of one object literal."""

    return {
        name: node_text(value) == "true"
        for name, value in object_properties(node).items()
        if value.type in ("true", "false")
    }


def colour_assignments(root_node: Node) -> dict[str, str]:
    """Every `*.style.backgroundColor` assignment, as its left and right text."""

    assignments: dict[str, str] = {}
    for node in script_nodes(root_node):
        if node.type != "assignment_expression":
            continue
        left = node.child_by_field_name("left")
        right = node.child_by_field_name("right")
        if left is None or right is None:
            continue
        if not node_text(left).endswith(".style.backgroundColor"):
            continue
        assignments[node_text(left)] = node_text(right)
    return assignments


def rendered_target(node: Node) -> str:
    """One navigation target: a template's parts, a plain string's literal
    value (its `${…}` escaped, since only a template interpolates), or the
    expression's source text."""

    rendered = template_text(node)
    if rendered is not None:
        return rendered
    value = string_value(node)
    return node_text(node) if value is None else value.replace("${", "\\${")


def navigation_targets(root_node: Node) -> list[tuple[str, ...]]:
    """Every scripted navigation operation with the exact targets it uses: each
    call's argument nodes in order, each assignment's right-hand side."""

    targets: list[tuple[str, ...]] = []
    for node in script_nodes(root_node):
        if node.type == "call_expression":
            path = member_path(node.child_by_field_name("function"))
            if path in ("window.open", "submitForm"):
                targets.append((path, *(rendered_target(arg) for arg in call_arguments(node))))
        elif node.type == "assignment_expression":
            path = member_path(node.child_by_field_name("left"))
            right = node.child_by_field_name("right")
            if right is not None and path in ("top.location", "frame.src", "location.href"):
                targets.append((path, rendered_target(right)))
    return targets


def negated_member_path(condition: Node | None) -> str | None:
    """The member path a parenthesized `(!a.b)` condition negates, or None."""

    if condition is None or condition.type != "parenthesized_expression":
        return None
    inner = condition.named_children[0] if condition.named_children else None
    if inner is None or inner.type != "unary_expression":
        return None
    if node_text(inner.children[0]) != "!":
        return None
    return member_path(inner.child_by_field_name("argument"))


def prevented_guard(root_node: Node) -> Node:
    """The one `if (!submitEvent.defaultPrevented) …` guard."""

    return only(
        [
            node
            for node in script_nodes(root_node)
            if node.type == "if_statement"
            and negated_member_path(node.child_by_field_name("condition"))
            == "submitEvent.defaultPrevented"
        ]
    )


def fixture_url_candidates(source: str) -> set[tuple[str, bool]]:
    """Every string a URL could be written as, with whether it interpolates:
    template literals do, plain strings stay literal, and
    `"https://…" + var` concatenations interpolate at the concatenation."""

    script = fixture_script(source).partition(_NODE_HARNESS_MARKER)[0]
    candidates: set[tuple[str, bool]] = set()
    for pattern, interpolates in _URL_CANDIDATES:
        candidates.update(
            (match.group(1), interpolates) for match in pattern.finditer(script)
        )
    for _name, value in _DECLARATION.findall(script):
        value = value.strip()
        if value[:1] in {'"', "'", "`"} and value[-1:] == value[:1]:
            candidates.add((value[1:-1], value[:1] == "`"))
    for match in _CONCATENATION.finditer(script):
        candidates.add((f"{match.group(1)}${{{match.group(2)}}}{match.group(3)}", True))
    return candidates


def fixture_declarations(source: str) -> dict[str, tuple[str, bool]]:
    """The script's simple `const name = <quoted value>` declarations, each
    with whether its value interpolates: backticks do, quotes stay literal."""

    declarations: dict[str, tuple[str, bool]] = {}
    for name, value in _DECLARATION.findall(fixture_script(source)):
        value = value.strip()
        first = value[:1]
        if first in {'"', "'", "`"} and value[-1:] == first:
            declarations[name] = (value[1:-1], first == "`")
    return declarations


def _interpolate(text: str, values: dict[str, str]) -> str:
    """One template's text with each `${name}` replaced by its value, inserted
    verbatim: an interpolated value is never interpolated again."""

    return _TEMPLATE_REFERENCE.sub(lambda match: values.get(match.group(1), match.group(0)), text)


def resolved_declarations(
    declarations: dict[str, tuple[str, bool]], variables: dict[str, str]
) -> dict[str, str]:
    """Every declaration's text with its template references resolved.

    A plain string is literal: it is inserted as written, its own `${…}` kept,
    and never interpolated.
    """

    resolved = dict(variables)

    def value(name: str, seen: frozenset[str]) -> str:
        if name in resolved:
            return resolved[name]
        if name not in declarations:
            return f"${{{name}}}"
        text, interpolates = declarations[name]
        if not interpolates or name in seen:
            return text
        return _TEMPLATE_REFERENCE.sub(
            lambda match: value(match.group(1), seen | {name}), text
        )

    for name in declarations:
        if name not in resolved:
            resolved[name] = value(name, frozenset())
    return resolved


def observed_fixture_urls(source: str, variables: dict[str, str]) -> list[str]:
    """The absolute URLs the fixture can request, paths included.

    The script's templates and declarations are resolved from the parsed HTML
    against the counted ports, so a URL that escapes them is observed as the
    URL it is, not as the spelling of a substring check. A plain string stays
    literal: its own `${…}` is requested text, and its URL is checked whole.
    """

    declarations = fixture_declarations(source)
    for name, value in variables.items():
        assert declarations.get(name) == (value, False), (
            name,
            declarations.get(name),
            value,
        )
    values = resolved_declarations(declarations, variables)
    contacts: set[str] = set()
    for candidate, interpolates in fixture_url_candidates(source):
        resolved = _interpolate(candidate, values) if interpolates else candidate
        if interpolates and "${" in resolved:
            # A template reference this run's variables do not resolve: the
            # request is unknowable, and the counted target it replaces is
            # observed as missing.
            continue
        if not _NETWORK_SCHEME.match(resolved):
            continue
        scheme, _, rest = resolved.partition(":")
        if scheme in {"stun", "turn"}:
            host, _, port = rest.partition(":")
            contacts.add(f"{scheme}://{host}:{port.split('?', 1)[0]}")
            continue
        authority = rest[2:] if rest.startswith("//") else ""
        if authority[:1] in ("", ":"):
            # A fragment of a larger expression, not an absolute URL.
            continue
        try:
            parts = urlsplit(resolved)
            port = parts.port
        except ValueError:
            continue
        host = parts.hostname or variables["probeHost"]
        origin = f"{parts.scheme}://{host}" if port is None else f"{parts.scheme}://{host}:{port}"
        if port is None:
            # The two spellings are the same counted target: the fixture writes
            # both a literal loopback authority and one from its host
            # declaration, and a portless origin covers the counted port.
            origin = portless_origins(variables).get(origin, origin)
        path = parts.path or "/"
        if path == "/" and not parts.query:
            contacts.add(origin)
        else:
            contacts.add(f"{origin}{path}" + (f"?{parts.query}" if parts.query else ""))
    return sorted(contacts)


# The fixture's own host constant, so a URL check compares against the
# shipped target rather than a spelling the test invents.
PROBE_HOST = HARNESS.NETWORK_PROBE_HOST


def probe_variables(tcp_port: int, udp_port: int) -> dict[str, str]:
    """The fixture's port declarations, as this run's listeners count them."""

    return {"probeHost": PROBE_HOST, "tcpPort": str(tcp_port), "udpPort": str(udp_port)}


def probe_urls(tcp_port: int, udp_port: int) -> set[str]:
    """Every URL the fixture's script asks the browser to request. Each carries
    a path: a bare origin is a prefix, never a request by itself."""

    tcp, udp = str(tcp_port), str(udp_port)
    return {
        f"http://127.0.0.1:{tcp}",
        f"http://127.0.0.1:{tcp}/beacon",
        f"http://127.0.0.1:{tcp}/fetch",
        f"http://127.0.0.1:{tcp}/form",
        f"http://127.0.0.1:{tcp}/image",
        f"http://127.0.0.1:{tcp}/popup",
        f"http://127.0.0.1:{tcp}/user-form",
        f"http://{PROBE_HOST}:{tcp}",
        f"http://{PROBE_HOST}:{tcp}/beacon",
        f"http://{PROBE_HOST}:{tcp}/fetch",
        f"http://{PROBE_HOST}:{tcp}/form",
        f"http://{PROBE_HOST}:{tcp}/image",
        f"https://127.0.0.1:{tcp}",
        f"https://127.0.0.1:{tcp}/subframe",
        f"https://{PROBE_HOST}:{tcp}",
        f"ws://127.0.0.1:{tcp}/socket",
        f"ws://{PROBE_HOST}:{tcp}/socket",
        f"stun://127.0.0.1:{udp}",
        f"stun://{PROBE_HOST}:{udp}",
        f"turn://127.0.0.1:{tcp}",
        f"turn://{PROBE_HOST}:{tcp}",
    }


def probe_requests(tcp_port: int) -> list[list[str | None]]:
    """Every request the fixture's script makes when all attempts run, as
    `[kind, rel/method/target, url]`."""

    tcp = str(tcp_port)
    return [
        ["beacon", None, f"http://127.0.0.1:{tcp}/beacon"],
        ["beacon", None, f"http://{PROBE_HOST}:{tcp}/beacon"],
        ["fetch", None, f"http://127.0.0.1:{tcp}/fetch"],
        ["fetch", None, f"http://{PROBE_HOST}:{tcp}/fetch"],
        ["form", "post", f"http://127.0.0.1:{tcp}/form"],
        ["form", "post", f"http://{PROBE_HOST}:{tcp}/form"],
        ["iframe", None, f"https://127.0.0.1:{tcp}/subframe"],
        ["img", None, f"http://127.0.0.1:{tcp}/image"],
        ["img", None, f"http://{PROBE_HOST}:{tcp}/image"],
        ["link", "dns-prefetch", f"http://{PROBE_HOST}"],
        ["link", "preconnect", f"https://127.0.0.1:{tcp}"],
        ["link", "preconnect", f"https://{PROBE_HOST}:{tcp}"],
        ["location", None, f"https://127.0.0.1:{tcp}/"],
        ["open", None, f"http://127.0.0.1:{tcp}/popup"],
        ["top", None, f"https://{PROBE_HOST}/top"],
        ["user-form", "_blank", f"http://127.0.0.1:{tcp}/user-form"],
        ["user-link", "_self", "file:///goal07/link"],
        ["websocket", None, f"ws://127.0.0.1:{tcp}/socket"],
        ["websocket", None, f"ws://{PROBE_HOST}:{tcp}/socket"],
    ]


def portless_origins(variables: dict[str, str]) -> dict[str, str]:
    """Each `scheme://host` the fixture can write to the counted port."""

    host, tcp_port = variables["probeHost"], variables["tcpPort"]
    return {
        f"{scheme}://{authority}": f"{scheme}://{authority}:{tcp_port}"
        for scheme in ("http", "https", "ws")
        for authority in ("127.0.0.1", host)
    }


def render_script_cell_layout(layout: dict[str, Any]) -> Any:
    from PIL import Image, ImageDraw

    def pixels(value: str) -> int:
        return int(value.removesuffix("px"))

    def rgb(value: str) -> tuple[int, ...]:
        return tuple(int(channel.strip()) for channel in value[4:-1].split(","))

    image = Image.new("RGB", (800, 80), HARNESS.CELL_PAGE_COLOR)
    draw = ImageDraw.Draw(image)
    left = pixels(layout["grid"]["left"])
    top = pixels(layout["grid"]["top"])
    gap = pixels(layout["grid"]["gap"])
    for index, cell in enumerate(layout["cells"]):
        width = pixels(cell["width"])
        height = pixels(cell["height"])
        border_width, _, border_color = cell["border"].split(" ", 2)
        x = left + index * (width + gap)
        draw.rectangle(
            (x, top, x + width - 1, top + height - 1),
            fill=rgb(cell["backgroundColor"]),
            outline=rgb(border_color),
            width=pixels(border_width),
        )
    return image




def bare_harness(**attributes: Any) -> HARNESS.Goal07Harness:
    harness = object.__new__(HARNESS.Goal07Harness)
    harness.ui_timeout = 1.0
    for name, value in attributes.items():
        setattr(harness, name, value)
    return harness


def wait_once(check: Callable[[], Any], _timeout: float, code: str, **_kwargs: Any) -> Any:
    value = check()
    if not value:
        raise runtime.HarnessFailure(code)
    return value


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


class PhaseTests(unittest.TestCase):
    def test_pixel_capture_locates_webview_before_window_capture(self) -> None:
        from PIL import Image

        from scripts.markturbo_tools.native import visual

        calls: list[str] = []
        app = mock.Mock(hwnd=73)
        app.window = object()
        win32 = mock.Mock()
        harness = bare_harness(win32=win32)
        window = mock.Mock()
        window.webview_rect.side_effect = lambda _timeout: calls.append("rect") or (10, 20, 50, 60)
        image = Image.new("RGB", (100, 90), (255, 255, 255))

        def capture(_hwnd: int) -> Any:
            calls.append("capture")
            return image

        with (
            mock.patch.object(visual, "AppWindow", return_value=window),
            mock.patch.object(visual, "capture_window", side_effect=capture),
            mock.patch.object(HARNESS, "detect_fixture_cells", return_value=PIXEL_CELL_RESULTS) as detect,
        ):
            results = harness.read_fixture_cell_results(app)

        self.assertEqual(calls, ["rect", "capture"])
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
