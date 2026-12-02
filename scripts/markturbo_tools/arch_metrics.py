"""Goal 23 size and coupling measures, reproducible from a clean checkout."""

from __future__ import annotations

import json
from collections.abc import Iterator
from pathlib import Path

import tree_sitter_rust
from tree_sitter import Language, Node, Parser


ROOT = Path(__file__).resolve().parents[2]
OVERSIZED_PRODUCTION_LINES = 1500
SLICE_PREFIXES = ("crates/mt-app/src/state/", "crates/mt-app/src/ui/")
UI_PATH_PREFIX = "crate::ui::"
ALLOWED_UI_SEGMENT = "motion"
_STATE_FILES = ("crates/mt-app/src/state.rs",)
_TOKEN_GROUPS = frozenset({"(", ")", "[", "]", "{", "}"})
_PATH_NODES = frozenset({"scoped_identifier", "scoped_type_identifier"})
_CFG_SIBLINGS = frozenset({"attribute_item", "line_comment", "block_comment"})
_USE_SEGMENT_NODES = frozenset({"identifier", "crate", "self", "super"})

_PARSER = Parser(Language(tree_sitter_rust.language()))


def node_text(node: Node) -> str:
    """One parsed node's exact source text."""
    return node.text.decode("utf-8")


def rust_nodes(root_node: Node) -> Iterator[Node]:
    """Every node of one parsed source, parents before children."""
    yield root_node
    for child in root_node.children:
        yield from rust_nodes(child)


def source_tree(path: Path) -> Node:
    """The tree-sitter root node of one Rust source file."""
    return _PARSER.parse(path.read_bytes()).root_node


def rust_sources(root: Path) -> list[Path]:
    """Every Rust source under the crates' `src` trees."""
    return [
        path
        for crate in sorted((root / "crates").iterdir())
        for path in sorted((crate / "src").rglob("*.rs"))
    ]


def excluded_by_path(relative: str) -> bool:
    """Test-only sources the audit counts out by their path."""
    parts = relative.split("/")
    stem = parts[-1].removesuffix(".rs")
    return (
        "tests" in parts[3:-1]
        or "test_support" in parts
        or stem == "test_support"
        or stem.startswith("test_support")
    )


def token_tree_arguments(token_tree: Node) -> list[list[Node]]:
    """The top-level comma-separated argument token groups of a Rust token tree."""
    arguments: list[list[Node]] = []
    current: list[Node] = []
    for child in token_tree.children:
        if child.type == ",":
            arguments.append(current)
            current = []
        elif child.type not in _TOKEN_GROUPS:
            current.append(child)
    arguments.append(current)
    return arguments


def cfg_predicate_value(tokens: list[Node]) -> bool | None:
    """One `cfg` predicate's value in every non-test build, or None when unknown.

    `test` is False outside a test build and every other atom is unknown, so
    `all(..)` is False when any branch is False, `any(..)` is False only when
    every branch is False, and `not(x)` negates a known branch.
    """
    if not tokens:
        return None
    head = node_text(tokens[0])
    rest = tokens[1:]
    if head == "test" and not rest:
        return False
    if head == "not" and len(rest) == 1 and rest[0].type == "token_tree":
        branches = token_tree_arguments(rest[0])
        if len(branches) != 1:
            return None
        value = cfg_predicate_value(branches[0])
        return None if value is None else not value
    if head in ("all", "any") and len(rest) == 1 and rest[0].type == "token_tree":
        values = [cfg_predicate_value(branch) for branch in token_tree_arguments(rest[0])]
        if head == "all":
            if any(value is False for value in values):
                return False
            return True if values and all(value is True for value in values) else None
        if values and all(value is False for value in values):
            return False
        return True if any(value is True for value in values) else None
    return None


def cfg_disables_in_non_test_builds(attribute_item: Node) -> bool:
    """Whether one attribute's `cfg` predicate cannot be true in a non-test build."""
    attribute = attribute_item.named_children[0] if attribute_item.named_children else None
    if attribute is None or attribute.type != "attribute":
        return False
    path = attribute.named_children[0] if attribute.named_children else None
    if path is None or path.type != "identifier" or node_text(path) != "cfg":
        return False
    arguments = attribute.child_by_field_name("arguments")
    if arguments is None or arguments.type != "token_tree":
        return False
    groups = token_tree_arguments(arguments)
    if len(groups) != 1:
        return False
    return cfg_predicate_value(groups[0]) is False


def excluded_items(root_node: Node) -> tuple[list[tuple[int, int]], list[str]]:
    """Rows of test-only items and the external mod files those items name."""
    rows: list[tuple[int, int]] = []
    external: list[str] = []

    def visit(container: Node) -> None:
        children = container.children
        index = 0
        while index < len(children):
            child = children[index]
            if child.type == "attribute_item" and cfg_disables_in_non_test_builds(child):
                following = index
                while following < len(children) and children[following].type in _CFG_SIBLINGS:
                    following += 1
                if following < len(children):
                    item = children[following]
                    rows.append((child.start_point[0], item.end_point[0]))
                    if item.type == "mod_item" and item.child_by_field_name("body") is None:
                        external.append(node_text(item.child_by_field_name("name")))
                    index = following + 1
                    continue
            if child.type in ("declaration_list", "mod_item"):
                visit(child)
            index += 1

    visit(root_node)
    return rows, external


def external_mod_file(path: Path, name: str) -> Path | None:
    """The file an external `mod name;` in `path` owns, when that file exists."""
    base = path.parent if path.name in ("mod.rs", "lib.rs", "main.rs") else path.parent / path.stem
    for candidate in (base / f"{name}.rs", base / name / "mod.rs"):
        if candidate.is_file():
            return candidate
    return None


def production_lines(path: Path) -> int:
    """Physical rows of one source outside every test-gated item."""
    lines = path.read_bytes().decode("utf-8", "replace").split("\n")
    if lines and lines[-1] == "":
        lines = lines[:-1]
    rows, _external = excluded_items(source_tree(path))
    excluded = {row for start, end in rows for row in range(start, end + 1)}
    return sum(1 for row in range(len(lines)) if row not in excluded)


def excluded_sources(root: Path, sources: list[Path]) -> set[str]:
    """Relative test-only sources: named by path or under a test-gated mod."""
    excluded: set[str] = set()
    relatives = {path: path.relative_to(root).as_posix() for path in sources}
    for path in sources:
        if excluded_by_path(relatives[path]):
            excluded.add(relatives[path])
    for path in sources:
        if relatives[path] in excluded:
            continue
        _rows, external = excluded_items(source_tree(path))
        for name in external:
            owned = external_mod_file(path, name)
            if owned is None:
                continue
            owned_relative = owned.relative_to(root).as_posix()
            excluded.add(owned_relative)
            if not owned_relative.endswith("/mod.rs"):
                continue
            directory = owned_relative.removesuffix("mod.rs")
            excluded.update(
                relative for relative in relatives.values() if relative.startswith(directory)
            )
    return excluded


def ui_segment(text: str) -> str:
    """The first segment of a `crate::ui::…` path."""
    return text[len(UI_PATH_PREFIX) :].split("::", 1)[0].split("{", 1)[0]


def source_module(path: Path) -> tuple[str, ...]:
    """The crate-relative module path one source file owns."""
    parts = path.parts
    index = len(parts) - 1 - parts[::-1].index("src")
    tail = parts[index + 1 :]
    name = tail[-1]
    if name in ("lib.rs", "main.rs") and len(tail) == 1:
        return ("crate",)
    segments = () if name == "mod.rs" else (name.removesuffix(".rs"),)
    return ("crate", *tail[:-1], *segments)


def use_paths(node: Node) -> list[tuple[tuple[str, ...], Node]]:
    """Every path one `use` tree names, with `crate`, `self` and `super` kept."""
    kind = node.type
    if kind in _USE_SEGMENT_NODES:
        return [((node_text(node),), node)]
    if kind == "scoped_identifier":
        path = node.child_by_field_name("path")
        name = node.child_by_field_name("name")
        if path is None or name is None:
            return []
        return [((*segments, node_text(name)), node) for segments, _entry in use_paths(path)]
    if kind == "use_as_clause":
        path = node.child_by_field_name("path")
        return [] if path is None else use_paths(path)
    if kind == "use_wildcard":
        entries = [
            (segments, node)
            for child in node.named_children
            for segments, _entry in use_paths(child)
        ]
        return [((*segments, "*"), entry) for segments, entry in entries]
    if kind == "use_list":
        return [entry for child in node.named_children for entry in use_paths(child)]
    if kind == "scoped_use_list":
        path = node.child_by_field_name("path")
        listing = node.child_by_field_name("list")
        if path is None or listing is None:
            return []
        return [
            (
                prefix if segments == ("self",) else (*prefix, *segments),
                entry_node,
            )
            for prefix, _prefix_node in use_paths(path)
            for entry in listing.named_children
            for segments, entry_node in use_paths(entry)
        ]
    return []


def resolved_use_path(segments: tuple[str, ...], module: tuple[str, ...]) -> tuple[str, ...] | None:
    """One `use` path resolved against its importing module, or None escaping the crate."""
    head = segments[0] if segments else ""
    if head == "crate":
        return ("crate", *segments[1:])
    if head == "self":
        return (*module, *segments[1:])
    if head == "super":
        steps = 0
        while steps < len(segments) and segments[steps] == "super":
            steps += 1
        parent = module
        for _ in range(steps):
            if len(parent) <= 1:
                return None
            parent = parent[:-1]
        return (*parent, *segments[steps:])
    return (*module, *segments)


def ui_reference(segments: tuple[str, ...]) -> str | None:
    """The `crate::ui::…` text one resolved path names, or None when it stays allowed."""
    if segments[:2] != ("crate", "ui"):
        return None
    if len(segments) > 2 and segments[2] == ALLOWED_UI_SEGMENT:
        return None
    return "::".join(segments)


def inside_use_declaration(node: Node) -> bool:
    """Whether a node sits inside a `use` tree, resolved by `use_paths`."""
    parent = node.parent
    while parent is not None:
        if parent.type == "use_declaration":
            return True
        parent = parent.parent
    return False


def ui_references(path: Path) -> list[tuple[int, str]]:
    """Row and path of every parsed `crate::ui::…` reference outside `ui::motion`."""
    root_node = source_tree(path)
    module = source_module(path)
    references: list[tuple[int, str]] = []
    for node in rust_nodes(root_node):
        if node.type == "use_declaration":
            argument = node.child_by_field_name("argument")
            if argument is None:
                continue
            for segments, entry in use_paths(argument):
                resolved = resolved_use_path(segments, module)
                text = None if resolved is None else ui_reference(resolved)
                if text is not None:
                    references.append((entry.start_point[0] + 1, text))
            continue
        if node.type not in _PATH_NODES:
            continue
        if inside_use_declaration(node):
            continue
        text = node_text(node)
        if not text.startswith(UI_PATH_PREFIX):
            continue
        parent = node.parent
        if parent is not None and parent.type in _PATH_NODES and node_text(parent).startswith(UI_PATH_PREFIX):
            continue
        if ui_segment(text) == ALLOWED_UI_SEGMENT:
            continue
        references.append((node.start_point[0] + 1, text))
    return references


def state_sources(root: Path) -> list[Path]:
    """`state.rs` and every source under `state/`."""
    return [
        *(root / relative for relative in _STATE_FILES),
        *sorted((root / "crates/mt-app/src/state").rglob("*.rs")),
    ]


def metrics(root: Path) -> dict[str, object]:
    """The three Goal 23 measures for one checkout."""
    sources = rust_sources(root)
    excluded = excluded_sources(root, sources)
    measured = [
        (path, path.relative_to(root).as_posix())
        for path in sources
        if path.relative_to(root).as_posix() not in excluded
    ]
    oversized = []
    for path, relative in measured:
        if not relative.startswith(SLICE_PREFIXES):
            continue
        lines = production_lines(path)
        if lines > OVERSIZED_PRODUCTION_LINES:
            oversized.append({"path": relative, "production_lines": lines})
    oversized.sort(key=lambda entry: (-entry["production_lines"], entry["path"]))
    references = []
    for path in state_sources(root):
        relative = path.relative_to(root).as_posix()
        references.extend(
            {"file": relative, "line": line, "path": text}
            for line, text in ui_references(path)
        )
    references.sort(key=lambda entry: (entry["file"], entry["line"], entry["path"]))
    total = sum(production_lines(path) for path, _relative in measured)
    return {
        "oversized_files": oversized,
        "state_to_ui_refs": references,
        "total_production_rust_lines": total,
    }


def main() -> int:
    """Print the Goal 23 measures as JSON; fail while either limit is exceeded."""
    result = metrics(ROOT)
    print(json.dumps(result, indent=2))
    return 1 if result["oversized_files"] or result["state_to_ui_refs"] else 0


if __name__ == "__main__":
    raise SystemExit(main())
