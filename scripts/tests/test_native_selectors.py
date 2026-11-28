"""The native selector module against the Rust UI source it drives."""

from __future__ import annotations

import re
import tempfile
import unittest
from pathlib import Path
from typing import Any

from scripts.markturbo_tools.native import selectors

UI = Path(__file__).resolve().parents[2] / "crates" / "mt-app" / "src" / "ui"
TEST_MODULE = re.compile(r"\n#\[cfg\(test\)\]\s*\nmod tests\b")
TEST_ID = re.compile(r'\.test_id\("([^"]+)"\)')


def production_sources(root: Path) -> tuple[str, list[str]]:
    """Every UI source with its inline test module stripped, plus the files
    that were stripped.

    A file that mentions `#[cfg(test)]` but has no `mod tests` after it is an
    error: the strip must never silently stop working.
    """
    production: list[str] = []
    stripped: list[str] = []
    for path in sorted(root.glob("*.rs")):
        text = path.read_text(encoding="utf-8")
        match = TEST_MODULE.search(text)
        if match is not None:
            text = text[: match.start()]
            stripped.append(path.name)
        elif "#[cfg(test)]" in text:
            raise AssertionError(
                f"{path.name} mentions cfg(test) without an inline tests module"
            )
        production.append(text)
    return "\n".join(production), stripped


def selector_ids(module: Any) -> dict[str, str]:
    """Every string this module sends to the UI, keyed by its constant."""
    ids: dict[str, str] = {}
    for name, value in vars(module).items():
        if name.startswith("_"):
            continue
        if name == "EDITOR_NAME" and isinstance(value, str):
            ids[name] = value
        elif name.endswith("_AUTOMATION_ID") and isinstance(value, str):
            ids[name] = value
        elif name.endswith("_AUTOMATION_IDS"):
            values = value.values() if isinstance(value, dict) else value
            for nested in values:
                ids[f"{name}:{nested}"] = nested
        elif name == "CJK_OPTICS_VARIANTS":
            for variant_id, _ in value:
                ids[f"{name}:{variant_id}"] = variant_id
    return ids


def production_mentions(production: str, automation_id: str) -> bool:
    """Whether the production UI source carries the selector's literal, or
    the format template for a per-row id such as `recovery-restore-{index}`."""
    if f'"{automation_id}"' in production:
        return True
    prefix = automation_id.rpartition("-")[0]
    return bool(prefix) and f'"{prefix}-{{index}}"' in production


CONTAINER_CONSTRUCTORS = frozenset({"view", "overlay"})
PRESS_WRAPPERS = frozenset(
    {"press_feedback", "press_feedback_with_duration", "press_target"}
)
ELEMENT_EXPOSURE = (
    ".role(",
    ".label(",
    ".optional_label(",
    ".accessible(",
    ".on_press(",
    ".on_click(",
)
CHAIN_END = (".child(", ".child_unless(", ".children(", ";")


def _call_name(text: str, open_index: int) -> tuple[int, str]:
    start = open_index
    while start > 0 and (text[start - 1].isalnum() or text[start - 1] in "_:"):
        start -= 1
    return start, text[start:open_index].rstrip(":")


def _matching_open(text: str, close_index: int) -> int:
    depth = 0
    for at in range(close_index, -1, -1):
        if text[at] == ")":
            depth += 1
        elif text[at] == "(":
            depth -= 1
            if depth == 0:
                return at
    return -1


def _chain_base(text: str, end: int) -> tuple[int, str] | None:
    """The first call of the method chain whose last call ends at `end`,
    as `(name_start, name)`; `None` when the receiver is not a call chain."""
    at = end - 1
    while at >= 0 and text[at].isspace():
        at -= 1
    if at < 0 or text[at] != ")":
        return None
    while True:
        open_index = _matching_open(text, at)
        if open_index <= 0:
            return None
        name_start, name = _call_name(text, open_index)
        if not name:
            return None
        cursor = name_start
        while cursor > 0 and text[cursor - 1].isspace():
            cursor -= 1
        if cursor > 0 and text[cursor - 1] == ".":
            at = cursor - 2
            while at >= 0 and text[at].isspace():
                at -= 1
            continue
        return name_start, name


def _enclosing_call(text: str, name_start: int) -> str | None:
    """The call wrapping an expression that starts at `name_start`, when the
    text just before it is that call's opening parenthesis."""
    cursor = name_start
    while cursor > 0 and text[cursor - 1].isspace():
        cursor -= 1
    if cursor == 0 or text[cursor - 1] != "(":
        return None
    _, name = _call_name(text, cursor - 1)
    return name.rsplit("::", 1)[-1] or None


def plain_container_ids(production: str) -> set[str]:
    """`test_id` literals on a flat container a UIA walk looks through.

    Windows nsh exposes a view only when it carries a role, a label, an
    accessible override, a press handler or a press wrapper; a bare `view()`
    is a flat container, and UIA exposes its children instead
    (`nsh-platform-windows` `access::control_for` and `children`).
    """
    hidden: set[str] = set()
    for match in re.finditer(r'\.test_id\("([^"]+)"\)', production):
        tail = production[match.end():]
        cut = min(
            (
                found
                for found in (tail.find(call) for call in CHAIN_END)
                if found != -1
            ),
            default=len(tail),
        )
        if any(call in tail[:cut] for call in ELEMENT_EXPOSURE):
            continue
        base = _chain_base(production, match.start())
        if base is None:
            continue
        name_start, name = base
        if name.rsplit("::", 1)[-1] not in CONTAINER_CONSTRUCTORS:
            continue
        if _enclosing_call(production, name_start) in PRESS_WRAPPERS:
            continue
        hidden.add(match.group(1))
    return hidden


class SelectorGuardTests(unittest.TestCase):
    def test_every_selector_exists_in_production_ui_source(self) -> None:
        production, stripped = production_sources(UI)

        self.assertTrue(stripped, "the guard must strip at least one inline test module")
        self.assertGreater(len(TEST_ID.findall(production)), 0)
        for name, value in sorted(selector_ids(selectors).items()):
            with self.subTest(selector=name):
                self.assertTrue(
                    production_mentions(production, value),
                    f"{name} ({value!r}) is not in the production UI source",
                )

    def test_no_selector_points_at_a_plain_container_view(self) -> None:
        production, _ = production_sources(UI)

        hidden = plain_container_ids(production)
        offenders = {
            name: value
            for name, value in selector_ids(selectors).items()
            if value in hidden
        }
        self.assertEqual(offenders, {})

    def test_a_plain_container_is_flagged_and_exposed_controls_are_not(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "view.rs").write_text(
                "fn view() {\n"
                '    view().test_id("plain-container").flex_col().child(\n'
                '        text("child").test_id("exposed-text"),\n'
                "    );\n"
                '    overlay().test_id("plain-overlay");\n'
                '    view().test_id("labelled-group").label("Group");\n'
                '    view().test_id("role-group").role(AccessibilityRole::Group);\n'
                '    view().test_id("pressed-button").on_press(|| {});\n'
                '    prims::press_feedback(view().test_id("wrapped-button"));\n'
                '    input().test_id("field");\n'
                '    scroll().test_id("scroll-pane");\n'
                "}\n",
                encoding="utf-8",
            )
            production, _ = production_sources(root)

        self.assertEqual(plain_container_ids(production), {"plain-container", "plain-overlay"})

    def test_the_strip_removes_test_only_ids(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "view.rs").write_text(
                'fn view() { widget.test_id("production-id"); }\n\n'
                "#[cfg(test)]\nmod tests {\n"
                '    fn t() { widget.test_id("test-only-id"); }\n'
                "}\n",
                encoding="utf-8",
            )

            production, stripped = production_sources(root)

        self.assertEqual(stripped, ["view.rs"])
        self.assertIn('"production-id"', production)
        self.assertNotIn('"test-only-id"', production)

    def test_a_marker_without_an_inline_tests_module_fails_closed(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "view.rs").write_text(
                '#[cfg(test)]\nfn helper() {}\n'
                'fn view() { widget.test_id("production-id"); }\n',
                encoding="utf-8",
            )

            with self.assertRaisesRegex(AssertionError, "without an inline tests module"):
                production_sources(root)

    def test_consent_hold_outlasts_the_rust_charge(self) -> None:
        motion = (UI / "motion.rs").read_text(encoding="utf-8")
        match = re.search(r"FILAMENT_CHARGE_MS: f32 = ([\d.]+)", motion)
        self.assertIsNotNone(match)
        charge_seconds = float(match.group(1)) / 1000.0
        self.assertGreater(selectors.CONSENT_HOLD_SECONDS, charge_seconds)


if __name__ == "__main__":
    unittest.main()
