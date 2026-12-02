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
_PATH_NODES = frozenset({"scoped_identifier", "scoped_type_identifier", "scoped_use_list"})
_CFG_SIBLINGS = frozenset({"attribute_item", "line_comment", "block_comment"})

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


def cfg_test_kind(attribute_item: Node) -> str | None:
    """The test predicate one attribute carries: `test`, `any`, or None."""
    attribute = attribute_item.named_children[0] if attribute_item.named_children else None
    if attribute is None or attribute.type != "attribute":
        return None
    path = attribute.named_children[0] if attribute.named_children else None
    if path is None or path.type != "identifier" or node_text(path) != "cfg":
        return None
    arguments = attribute.child_by_field_name("arguments")
    if arguments is None or arguments.type != "token_tree":
        return None
    groups = token_tree_arguments(arguments)
    if len(groups) != 1:
        return None
    head = groups[0]
    if not head:
        return None
    if node_text(head[0]) == "test" and len(head) == 1:
        return "test"
    if node_text(head[0]) != "any" or len(head) < 2 or head[1].type != "token_tree":
        return None
    inner = token_tree_arguments(head[1])
    if any([node_text(token) for token in group] == ["test"] for group in inner):
        return "any"
    return None


def excluded_items(root_node: Node) -> tuple[list[tuple[int, int]], list[tuple[str, str]]]:
    """Rows of test-gated items and the external mod files those items name."""
    rows: list[tuple[int, int]] = []
    external: list[tuple[str, str]] = []

    def visit(container: Node) -> None:
        children = container.children
        index = 0
        while index < len(children):
            child = children[index]
            kind = cfg_test_kind(child) if child.type == "attribute_item" else None
            if kind is not None:
                following = index
                while following < len(children) and children[following].type in _CFG_SIBLINGS:
                    following += 1
                if following < len(children):
                    item = children[following]
                    rows.append((child.start_point[0], item.end_point[0]))
                    if item.type == "mod_item" and item.child_by_field_name("body") is None:
                        external.append((kind, node_text(item.child_by_field_name("name"))))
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
        for _kind, name in external:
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


def ui_references(root_node: Node) -> list[tuple[int, str]]:
    """Row and path of every parsed `crate::ui::…` reference outside `ui::motion`."""
    references: list[tuple[int, str]] = []
    for node in rust_nodes(root_node):
        if node.type not in _PATH_NODES:
            continue
        text = node_text(node)
        if not text.startswith(UI_PATH_PREFIX):
            continue
        parent = node.parent
        if parent is not None and parent.type in _PATH_NODES and node_text(parent).startswith(UI_PATH_PREFIX):
            continue
        if node.type == "scoped_use_list":
            for entry in node.named_children[-1].named_children:
                entry_text = node_text(entry)
                if ui_segment(f"{UI_PATH_PREFIX}{entry_text}") == ALLOWED_UI_SEGMENT:
                    continue
                references.append((entry.start_point[0] + 1, f"{UI_PATH_PREFIX}{entry_text}"))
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
            for line, text in ui_references(source_tree(path))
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
