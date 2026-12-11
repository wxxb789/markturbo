"""Shared Goal 07 test constants, HTML/JS AST inspectors, and harness helpers."""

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

from markturbo_tools.native import goal07 as HARNESS
from markturbo_tools.native import goal07_provider as PROVIDER
from markturbo_tools.native import (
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


