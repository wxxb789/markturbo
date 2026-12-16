"""Repository-wide hand-written source/config file line-count guard (<= 1,000 LOC)."""

from __future__ import annotations

from pathlib import Path

from .result import CheckContext, CheckResult
from .worktree import list_working_tree_paths

MAX_SOURCE_LOC = 1000

# Directories containing vendored code, test fixtures, captured evidence, or build outputs.
EXCLUDED_DIR_PREFIXES: tuple[str, ...] = (
    "vendor/",
    "fixtures/",
    "docs/evidence/",
    "target/",
    "node_modules/",
    "dist/",
    "build/",
)

# Extensions representing hand-written source, scripts, and structured config/CI files.
HANDWRITTEN_EXTENSIONS: frozenset[str] = frozenset(
    {
        ".rs",
        ".py",
        ".pyi",
        ".ts",
        ".tsx",
        ".js",
        ".jsx",
        ".mjs",
        ".cjs",
        ".sh",
        ".bash",
        ".ps1",
        ".yml",
        ".yaml",
        ".toml",
        ".iss",
    }
)

# Extensionless hand-written files (hooks, Dockerfiles, Makefiles, etc.).
HANDWRITTEN_EXACT_NAMES: frozenset[str] = frozenset(
    {
        "Dockerfile",
        "Containerfile",
        "Makefile",
        "Justfile",
        "pre-push",
        "pre-commit",
    }
)

# Lockfiles and generated artifacts that are excluded even if an extension overlaps.
EXCLUDED_EXACT_NAMES: frozenset[str] = frozenset(
    {
        "Cargo.lock",
        "uv.lock",
        "pnpm-lock.yaml",
        "package-lock.json",
        "packages.lock.json",
        "yarn.lock",
    }
)


def is_handwritten_source(relpath: str) -> bool:
    """Return True if ``relpath`` is an in-scope hand-written source or config file."""
    normalized = relpath.replace("\\", "/")
    if any(normalized.startswith(prefix) for prefix in EXCLUDED_DIR_PREFIXES):
        return False
    name = normalized.rsplit("/", 1)[-1]
    if name in EXCLUDED_EXACT_NAMES:
        return False
    if name in HANDWRITTEN_EXACT_NAMES or name.startswith("Dockerfile."):
        return True
    suffix = Path(name).suffix.lower()
    return suffix in HANDWRITTEN_EXTENSIONS


def count_physical_lines(data: bytes) -> int:
    """Count physical lines in ``data`` (matching ``wc -l`` + final non-terminated line)."""
    if not data:
        return 0
    return data.count(b"\n") + (0 if data.endswith(b"\n") else 1)


def scan_source_loc(
    root: Path, *, max_lines: int = MAX_SOURCE_LOC
) -> tuple[list[tuple[str, int]], int, str | None]:
    """Scan in-scope tracked + non-ignored hand-written files for line counts > ``max_lines``."""
    paths, error = list_working_tree_paths(root)
    if error is not None:
        return [], 0, error
    violations: list[tuple[str, int]] = []
    scanned = 0
    for rel in paths:
        if not is_handwritten_source(rel):
            continue
        target = root / rel
        if not target.is_file() or target.is_symlink():
            continue
        raw = target.read_bytes()
        if b"\x00" in raw[:8192]:
            continue
        scanned += 1
        lines = count_physical_lines(raw)
        if lines > max_lines:
            violations.append((rel, lines))
    violations.sort(key=lambda item: (-item[1], item[0]))
    return violations, scanned, None


def run(ctx: CheckContext) -> CheckResult:
    violations, scanned, error = scan_source_loc(ctx.root)
    if error is not None:
        return CheckResult("FAIL", f"source LOC scan failed: {error}", setup_error=True)
    if scanned == 0:
        return CheckResult("FAIL", "no hand-written source files found to scan", setup_error=True)
    if violations:
        lines = tuple(
            f"{rel}: {count} lines (limit {MAX_SOURCE_LOC})" for rel, count in violations[:25]
        )
        return CheckResult(
            "FAIL",
            f"source LOC: {len(violations)} file(s) exceed {MAX_SOURCE_LOC} lines (scanned {scanned})",
            lines,
        )
    return CheckResult(
        "PASS",
        f"source LOC: {scanned} hand-written file(s) <= {MAX_SOURCE_LOC} lines",
    )
