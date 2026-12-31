"""The native selector module against the Rust and TSX UI sources it drives."""

from __future__ import annotations

import re
import tempfile
import unittest
from pathlib import Path
from typing import Any

from markturbo_tools import arch_metrics
from markturbo_tools.native import selectors

APP = Path(__file__).resolve().parents[2] / "crates" / "mt-app"
UI = APP / "src" / "ui"
TSX_TEST_ID = re.compile(r"""\btestID=(?:"([^"]+)"|\{\s*(?:"([^"]+)"|'([^']+)'|`([^`]+)`)\s*\})""")
TSX_COMMENT = re.compile(r"/\*.*?\*/|^\s*//[^\n]*", re.DOTALL | re.MULTILINE)
TSX_EXPOSURE = re.compile(r"\b(?:role|aria-label|accessibilityLabel|accessible|onPress)\b")
TEST_ID = re.compile(r'\.test_id\("([^"]+)"\)')
_MOD_PATH = re.compile(r'path\s*=\s*"([^"]+)"')


def _explicit_mod_path(node: Any) -> str | None:
    sibling = node.prev_sibling
    while sibling is not None and sibling.type in {"attribute_item", "line_comment", "block_comment"}:
        if sibling.type == "attribute_item":
            match = _MOD_PATH.search(arch_metrics.node_text(sibling))
            if match is not None:
                return match.group(1)
        sibling = sibling.prev_sibling
    return None


def _has_inner_test_cfg(container: Any) -> bool:
    for child in container.children:
        if child.type == "inner_attribute_item" and arch_metrics.cfg_disables_in_non_test_builds(
            child, frozenset()
        ):
            return True
    return False


def _excluded_byte_ranges(root_node: Any) -> list[tuple[int, int]]:
    ranges: list[tuple[int, int]] = []
    for node in arch_metrics.rust_nodes(root_node):
        if node.type == "mod_item":
            body = node.child_by_field_name("body")
            if body is not None and _has_inner_test_cfg(body):
                ranges.append((node.start_byte, node.end_byte))
                continue
        if node.type != "attribute_item" or not arch_metrics.cfg_disables_in_non_test_builds(
            node, frozenset()
        ):
            continue
        item = node.next_sibling
        while item is not None and item.type in {"attribute_item", "line_comment", "block_comment"}:
            item = item.next_sibling
        if item is not None:
            ranges.append((node.start_byte, item.end_byte))
    return ranges


def _node_excluded(node: Any, ranges: list[tuple[int, int]]) -> bool:
    return any(start <= node.start_byte and node.end_byte <= end for start, end in ranges)


def _production_child_modules(path: Path) -> list[Path]:
    """Resolve non-test-gated external `mod name;` declarations in `path`,
    respecting enclosing inline `mod foo { ... }` directories and `#[path = ...]`.
    """
    root_node = arch_metrics.source_tree(path)
    if _has_inner_test_cfg(root_node):
        return []
    excluded = _excluded_byte_ranges(root_node)
    base_dir = path.parent if path.name in ("mod.rs", "lib.rs", "main.rs") else path.parent / path.stem
    children: list[Path] = []

    def walk(node: Any, mod_dir: Path, in_inline_mod: bool) -> None:
        if node != root_node and _node_excluded(node, excluded):
            return
        if node.type == "mod_item":
            name_node = node.child_by_field_name("name")
            body = node.child_by_field_name("body")
            if name_node is None:
                return
            name = arch_metrics.node_text(name_node)
            explicit = _explicit_mod_path(node)
            explicit_base = mod_dir if in_inline_mod else path.parent
            if body is None:
                if explicit is not None:
                    candidate = explicit_base / explicit
                    if candidate.is_file():
                        children.append(candidate)
                    return
                for candidate in (mod_dir / f"{name}.rs", mod_dir / name / "mod.rs"):
                    if candidate.is_file():
                        children.append(candidate)
                        return
                return
            next_dir = (explicit_base / explicit) if explicit is not None else (mod_dir / name)
            for child in body.children:
                walk(child, next_dir, True)
            return
        for child in node.children:
            walk(child, mod_dir, in_inline_mod)

    walk(root_node, base_dir, False)
    return children


def _production_files(root: Path) -> list[Path]:
    """Collect production UI Rust files reachable from `mod.rs` (when present),
    falling back to top-level non-test `*.rs` fixtures for synthetic test trees.
    """
    entry = root / "mod.rs"
    if entry.is_file():
        seen: set[Path] = set()
        order: list[Path] = []
        stack = [entry]
        while stack:
            current = stack.pop()
            if current in seen:
                continue
            seen.add(current)
            order.append(current)
            for child in reversed(_production_child_modules(current)):
                if child not in seen:
                    stack.append(child)
        return sorted(order)
    return sorted(
        path
        for path in root.glob("*.rs")
        if path.stem != "tests" and not path.stem.startswith("test_support")
    )


def _strip_test_spans(path: Path) -> tuple[str, bool]:
    """Strip every AST-parsed `#[cfg(test)]` item/statement by exact byte span."""
    raw = path.read_bytes()
    root_node = arch_metrics.source_tree(path)
    if _has_inner_test_cfg(root_node):
        return "", True
    ranges = sorted(_excluded_byte_ranges(root_node))
    if not ranges:
        return raw.decode("utf-8"), False
    merged: list[tuple[int, int]] = []
    for start, end in ranges:
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(merged[-1][1], end))
        else:
            merged.append((start, end))
    parts: list[bytes] = []
    cursor = 0
    for start, end in merged:
        parts.append(raw[cursor:start])
        cursor = end
    parts.append(raw[cursor:])
    return b"".join(parts).decode("utf-8"), True


def production_sources(root: Path) -> tuple[str, list[str]]:
    """Every production UI source reachable under `root` with every
    `#[cfg(test)]` item stripped via tree-sitter, plus the relative paths that
    had test items stripped.
    """
    production: list[str] = []
    stripped: list[str] = []
    for path in _production_files(root):
        relative = path.relative_to(root)
        cleaned, had_tests = _strip_test_spans(path)
        if had_tests:
            stripped.append(relative.as_posix())
        if cleaned:
            production.append(cleaned)
    return "\n".join(production), stripped


def tsx_sources(app: Path) -> list[str]:
    """Production TSX and TS under `app`, comments removed."""
    paths = [app / "App.tsx", *(app / "app").rglob("*.ts*")]
    return [
        TSX_COMMENT.sub("", path.read_text(encoding="utf-8"))
        for path in sorted(paths)
        if path.is_file() and not path.name.endswith((".test.ts", ".test.tsx", ".d.ts"))
    ]


def _tsx_id(match: re.Match[str]) -> str:
    literal = next(group for group in match.groups() if group is not None)
    return re.sub(r"\$\{[^}]*\}", "{index}", literal)


def tsx_mentions(sources: list[str]) -> str:
    """Each TSX `testID` as the quoted literal `production_mentions` reads."""
    return "\n".join(
        f'"{_tsx_id(match)}"' for source in sources for match in TSX_TEST_ID.finditer(source)
    )


def _opening_tag(source: str, start: int) -> str:
    depth = 0
    for at in range(start, len(source)):
        if source[at] == "{":
            depth += 1
        elif source[at] == "}":
            depth -= 1
        elif source[at] == ">" and depth == 0:
            return source[start : at + 1]
    return source[start:]


def plain_tsx_view_ids(sources: list[str]) -> set[str]:
    """`testID`s on a `<View>` a UIA walk looks through, as in Rust."""
    hidden: set[str] = set()
    for source in sources:
        for tag_start in re.finditer(r"<View\b", source):
            tag = _opening_tag(source, tag_start.start())
            if not TSX_EXPOSURE.search(tag):
                hidden.update(_tsx_id(match) for match in TSX_TEST_ID.finditer(tag))
    return hidden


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
        production += "\n" + tsx_mentions(tsx_sources(APP))
        for name, value in sorted(selector_ids(selectors).items()):
            with self.subTest(selector=name):
                self.assertTrue(
                    production_mentions(production, value),
                    f"{name} ({value!r}) is not in the production UI source",
                )

    def test_no_selector_points_at_a_plain_container_view(self) -> None:
        production, _ = production_sources(UI)

        hidden = plain_container_ids(production) | plain_tsx_view_ids(tsx_sources(APP))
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

    def test_tsx_ids_are_read_and_plain_views_are_flagged(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            app = Path(temporary)
            (app / "app").mkdir()
            (app / "App.tsx").write_text(
                '<View testID="plain"><Text testID={"text"} /></View>\n'
                '<View testID="pressed" onPress={() => open()} />\n'
                "<View role=\"button\" testID={`row-${index()}`} />\n"
                '{/* <View testID="commented" /> */}\n',
                encoding="utf-8",
            )
            (app / "app" / "a.test.tsx").write_text('<View testID="test-only" />', encoding="utf-8")
            sources = tsx_sources(app)

        self.assertEqual(
            tsx_mentions(sources).split("\n"), ['"plain"', '"text"', '"pressed"', '"row-{index}"']
        )
        self.assertEqual(plain_tsx_view_ids(sources), {"plain"})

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

    def test_test_only_helper_above_production_code_is_stripped_without_dropping_production(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "view.rs").write_text(
                '#[cfg(test)]\nfn helper() { widget.test_id("test-helper-id"); }\n'
                'fn view() { widget.test_id("production-id"); }\n',
                encoding="utf-8",
            )

            production, stripped = production_sources(root)

        self.assertEqual(stripped, ["view.rs"])
        self.assertIn('"production-id"', production)
        self.assertNotIn('"test-helper-id"', production)

    def test_nested_production_modules_follow_mod_graph_and_ignore_unreferenced_or_test_files(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "panel").mkdir()
            (root / "panel" / "tests").mkdir()
            (root / "mod.rs").write_text("pub mod panel;\n", encoding="utf-8")
            (root / "panel.rs").write_text(
                "mod child;\n"
                '#[cfg(test)]\nmod tests /* external */;\n'
                '#[cfg(test)]\nmod test_only_helper;\n'
                'fn panel() { widget.test_id("panel-root"); }\n',
                encoding="utf-8",
            )
            (root / "panel" / "child.rs").write_text(
                'fn child() { widget.test_id("panel-child"); }\n',
                encoding="utf-8",
            )
            (root / "panel" / "retired.rs").write_text(
                'fn retired() { widget.test_id("retired-id"); }\n',
                encoding="utf-8",
            )
            (root / "panel" / "test_only_helper.rs").write_text(
                'fn helper() { widget.test_id("test-helper-file-id"); }\n',
                encoding="utf-8",
            )
            (root / "panel" / "tests" / "mod.rs").write_text(
                'fn t() { widget.test_id("external-test-only"); }\n',
                encoding="utf-8",
            )

            production, stripped = production_sources(root)

        self.assertEqual(stripped, ["panel.rs"])
        self.assertIn('"panel-root"', production)
        self.assertIn('"panel-child"', production)
        self.assertNotIn('"retired-id"', production)
        self.assertNotIn('"test-helper-file-id"', production)
        self.assertNotIn('"external-test-only"', production)

    def test_inline_mod_inner_cfg_comments_and_same_line_items_are_handled_precisely(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            (root / "panel").mkdir()
            (root / "mod.rs").write_text(
                "#[cfg(test)] mod tests;\n"
                "// Note mentioning #[cfg(test)] stays harmless.\n"
                "mod panel {\n"
                "    mod child;\n"
                '    #[path = "custom.rs"] mod renamed;\n'
                "}\n"
                "mod probe {\n    #![cfg(test)]\n    mod leaked;\n}\n"
                "mod inner_test_only;\n",
                encoding="utf-8",
            )
            (root / "panel" / "child.rs").write_text(
                '#[cfg(test)] mod tests {} fn field() { widget.test_id("real-id"); }\n',
                encoding="utf-8",
            )
            (root / "panel" / "custom.rs").write_text(
                'fn custom() { widget.test_id("custom-id"); }\n',
                encoding="utf-8",
            )
            (root / "custom.rs").write_text(
                'fn wrong_custom() { widget.test_id("wrong-custom-id"); }\n',
                encoding="utf-8",
            )
            (root / "child.rs").write_text(
                'fn orphan() { widget.test_id("orphan-id"); }\n',
                encoding="utf-8",
            )
            (root / "probe").mkdir()
            (root / "probe" / "leaked.rs").write_text(
                'fn leaked() { widget.test_id("inner-mod-leaked-id"); }\n',
                encoding="utf-8",
            )
            (root / "inner_test_only.rs").write_text(
                '#![cfg(test)]\nfn helper() { widget.test_id("inner-test-id"); }\n',
                encoding="utf-8",
            )

            production, stripped = production_sources(root)

        self.assertEqual(stripped, ["inner_test_only.rs", "mod.rs", "panel/child.rs"])
        self.assertIn('"real-id"', production)
        self.assertIn('"custom-id"', production)
        self.assertNotIn('"wrong-custom-id"', production)
        self.assertNotIn('"orphan-id"', production)
        self.assertNotIn('"inner-mod-leaked-id"', production)
        self.assertNotIn('"inner-test-id"', production)

    def test_consent_hold_outlasts_the_rust_charge(self) -> None:
        motion = (UI / "motion.rs").read_text(encoding="utf-8")
        match = re.search(r"FILAMENT_CHARGE_MS: f32 = ([\d.]+)", motion)
        self.assertIsNotNone(match)
        charge_seconds = float(match.group(1)) / 1000.0
        self.assertGreater(selectors.CONSENT_HOLD_SECONDS, charge_seconds)


if __name__ == "__main__":
    unittest.main()
