"""Shared harness check result types, formatting, and execution engine (stdlib only)."""

from __future__ import annotations

import json
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from pathlib import Path
from typing import Literal

from .proc import canonical_path

Status = Literal["PASS", "FAIL", "SKIP", "BOUNDARY"]

SCHEMA_VERSION = 1
MAX_LINES_PER_CHECK = 25
MAX_TOTAL_FAILURE_LINES = 120
EXIT_OK = 0
EXIT_FAILED = 1
EXIT_SETUP = 2


@dataclass(frozen=True)
class CheckContext:
    """Per-run inputs a check may rely on; never read argv or cwd inside a check."""

    root: Path
    ci: bool = False
    base: str | None = None
    head: str | None = None

    def __post_init__(self) -> None:
        object.__setattr__(self, "root", Path(canonical_path(self.root)))


@dataclass(frozen=True)
class CheckResult:
    status: Status
    detail: str
    lines: tuple[str, ...] = ()
    setup_error: bool = False


@dataclass(frozen=True)
class CheckSpec:
    id: str
    title: str
    groups: tuple[str, ...]
    run: Callable[[CheckContext], CheckResult]
    required: bool = True


@dataclass(frozen=True)
class ExecutedCheck:
    spec: CheckSpec
    status: Status
    detail: str
    ms: int
    lines: tuple[str, ...] = ()
    setup_error: bool = False


def execute_checks(
    specs: Sequence[CheckSpec], ctx: CheckContext
) -> tuple[bool, bool, list[str], list[ExecutedCheck]]:
    """Run checks in declared order; rewrite required non-PASS to FAIL before counting."""
    executed: list[ExecutedCheck] = []
    partial: list[str] = []
    failed = False
    setup_error = False
    ran_count = 0
    for spec in specs:
        started = time.perf_counter()
        try:
            raw = spec.run(ctx)
        except Exception as exc:  # one broken check must not abort the verdict
            raw = CheckResult(
                "FAIL", f"check crashed: {type(exc).__name__}: {exc}", setup_error=True
            )
        elapsed_ms = round((time.perf_counter() - started) * 1000)
        status: Status = raw.status
        detail = raw.detail
        if raw.setup_error:
            setup_error = True
            status = "FAIL"
        elif spec.required and status != "PASS":
            if status in ("SKIP", "BOUNDARY"):
                detail = f"required check returned {status}: {detail}"
            status = "FAIL"
        if status in ("PASS", "FAIL"):
            ran_count += 1
        if status == "FAIL":
            failed = True
        elif status in ("SKIP", "BOUNDARY"):
            partial.append(spec.id)
        executed.append(
            ExecutedCheck(spec, status, detail, elapsed_ms, raw.lines, raw.setup_error)
        )
    if ran_count == 0:
        return False, setup_error, partial, executed
    return not failed, setup_error, partial, executed


def render_human(
    ok: bool, partial: Sequence[str], executed: Sequence[ExecutedCheck]
) -> str:
    out: list[str] = []
    remaining_budget = MAX_TOTAL_FAILURE_LINES
    for item in executed:
        seconds = item.ms / 1000.0
        out.append(f"{item.status:<4}  {item.spec.id} ({item.detail}) [{seconds:.2f}s]")
        if item.status == "FAIL" and item.lines and remaining_budget > 0:
            shown = item.lines[: min(MAX_LINES_PER_CHECK, remaining_budget)]
            for line in shown:
                out.append(f"  {line}")
            remaining_budget -= len(shown)
            hidden = len(item.lines) - len(shown)
            if hidden > 0:
                out.append(f"  ... ({hidden} more line(s) truncated)")
    if executed:
        out.append("")
        out.append("Timing (slowest first):")
        for item in sorted(executed, key=lambda check: check.ms, reverse=True):
            out.append(f"  {item.ms / 1000.0:6.2f}s  {item.spec.id}")
    passed_n = sum(1 for item in executed if item.status == "PASS")
    failed_n = sum(1 for item in executed if item.status == "FAIL")
    skipped_n = sum(
        1 for item in executed if item.status in ("SKIP", "BOUNDARY")
    )
    out.append(f"{passed_n} passed, {failed_n} failed, {skipped_n} skipped")
    if passed_n + failed_n == 0:
        out.append("GATE: FAIL (no checks executed)")
    elif not ok:
        out.append("GATE: FAIL")
    elif partial:
        out.append(f"GATE: PASS (partial: {', '.join(partial)})")
    else:
        out.append("GATE: PASS")
    return "\n".join(out)


def render_json(
    ok: bool, partial: Sequence[str], executed: Sequence[ExecutedCheck]
) -> str:
    payload = {
        "schema_version": SCHEMA_VERSION,
        "ok": ok,
        "partial": list(partial),
        "checks": [
            {
                "id": item.spec.id,
                "status": item.status,
                "detail": item.detail,
                "ms": item.ms,
            }
            for item in executed
        ],
    }
    return json.dumps(payload, indent=2)


def render_list(
    specs: Sequence[CheckSpec], groups: Sequence[str], *, as_json: bool = False
) -> str:
    if as_json:
        payload = {
            "schema_version": SCHEMA_VERSION,
            "groups": list(groups),
            "checks": [
                {
                    "id": check.id,
                    "groups": list(check.groups),
                    "title": check.title,
                    "required": check.required,
                }
                for check in specs
            ],
        }
        return json.dumps(payload, indent=2)
    out = [f"groups: {', '.join(groups)}"]
    out.extend(
        f"{check.id}  [{', '.join(check.groups)}]  {check.title}"
        for check in specs
    )
    return "\n".join(out)
