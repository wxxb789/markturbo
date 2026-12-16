"""Static Python lint (ruff) and typecheck (pyright) guards for ``.harness/``."""

from __future__ import annotations

import sys
from pathlib import Path

from .proc import normalize_lines, resolve_executable, run_cmd
from .result import CheckContext, CheckResult

LINT_TIMEOUT_SECS = 120.0
TYPECHECK_TIMEOUT_SECS = 180.0

# Core typed harness modules checked by pyright (0 errors baseline).
PYRIGHT_TARGETS: tuple[str, ...] = (
    ".harness/lib",
    ".harness/markturbo_tools/checks.py",
    ".harness/markturbo_tools/cli.py",
    ".harness/mt.py",
)


def _resolve_tool(name: str) -> str | None:
    """Prefer the active Python environment's script dir, then fall back to PATH."""
    scripts_dir = Path(sys.executable).resolve().parent
    suffixes = (".exe", "") if sys.platform == "win32" else ("",)
    for suffix in suffixes:
        candidate = scripts_dir / f"{name}{suffix}"
        if candidate.is_file():
            return str(candidate)
    return resolve_executable(name)


def run_ruff(ctx: CheckContext) -> CheckResult:
    """Run ``ruff check`` over ``.harness/`` using ``.harness/pyproject.toml``."""
    binary = _resolve_tool("ruff")
    if binary is None:
        return CheckResult(
            "FAIL",
            "ruff not found in .harness environment or PATH",
            setup_error=True,
        )
    config = ctx.root / ".harness" / "pyproject.toml"
    if not config.is_file():
        return CheckResult(
            "FAIL",
            f"missing ruff config: {config}",
            setup_error=True,
        )
    outcome = run_cmd(
        [binary, "check", "--config", str(config), str(ctx.root / ".harness")],
        cwd=ctx.root,
        timeout=LINT_TIMEOUT_SECS,
    )
    if outcome.setup_error:
        return CheckResult("FAIL", f"ruff failed to start: {outcome.stderr}", setup_error=True)
    if outcome.timed_out:
        return CheckResult("FAIL", outcome.timeout_detail)
    if outcome.returncode != 0:
        lines = normalize_lines(outcome.stdout) + normalize_lines(outcome.stderr)
        return CheckResult(
            "FAIL",
            f"ruff check failed (exit {outcome.returncode})",
            tuple(lines[:25]),
        )
    return CheckResult("PASS", "ruff check clean (.harness)")


def run_pyright(ctx: CheckContext) -> CheckResult:
    """Run ``pyright`` over the core typed ``.harness/`` modules."""
    binary = _resolve_tool("pyright")
    if binary is None:
        return CheckResult(
            "FAIL",
            "pyright not found in .harness environment or PATH",
            setup_error=True,
        )
    targets = [str(ctx.root / rel) for rel in PYRIGHT_TARGETS if (ctx.root / rel).exists()]
    if not targets:
        return CheckResult(
            "FAIL",
            "no pyright targets found under .harness/",
            setup_error=True,
        )
    outcome = run_cmd(
        [binary, "--project", str(ctx.root / ".harness"), *targets],
        cwd=ctx.root,
        timeout=TYPECHECK_TIMEOUT_SECS,
    )
    if outcome.setup_error:
        return CheckResult("FAIL", f"pyright failed to start: {outcome.stderr}", setup_error=True)
    if outcome.timed_out:
        return CheckResult("FAIL", outcome.timeout_detail)
    if outcome.returncode != 0:
        lines = normalize_lines(outcome.stdout) + normalize_lines(outcome.stderr)
        return CheckResult(
            "FAIL",
            f"pyright failed (exit {outcome.returncode})",
            tuple(lines[:25]),
        )
    return CheckResult("PASS", f"pyright clean ({len(targets)} target(s))")
