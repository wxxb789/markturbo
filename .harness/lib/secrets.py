"""Secret scan: gitleaks over tracked + untracked-non-ignored working-tree files."""

from __future__ import annotations

import json
import tempfile
from pathlib import Path

from .proc import failure_lines, resolve_executable, run_cmd
from .result import CheckContext, CheckResult
from .worktree import stage_working_tree

CONFIG_NAME = ".gitleaks.toml"
SCAN_TIMEOUT_SECS = 300.0


def _leak_lines(report_path: Path) -> tuple[str, ...] | None:
    try:
        findings = json.loads(report_path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if not isinstance(findings, list):
        return None
    lines: list[str] = []
    for finding in findings:
        if not isinstance(finding, dict):
            continue
        path = finding.get("File") or "?"
        line = finding.get("StartLine") or "?"
        rule = finding.get("RuleID") or "secret"
        lines.append(f"{path}:{line}: {rule}")
    return tuple(lines)


def run(ctx: CheckContext) -> CheckResult:
    config = ctx.root / CONFIG_NAME
    if not config.is_file():
        return CheckResult(
            "FAIL",
            f"missing committed gitleaks config: {config}",
            setup_error=True,
        )

    executable = resolve_executable("gitleaks")
    if executable is None:
        if ctx.ci:
            return CheckResult(
                "FAIL",
                "gitleaks not found on PATH; CI=true requires the secret scan",
            )
        return CheckResult(
            "SKIP",
            "gitleaks not found on PATH; install it or run with CI=true to require it",
        )

    with tempfile.TemporaryDirectory(
        prefix="markturbo-gitleaks-", ignore_cleanup_errors=True
    ) as tmpdir:
        tmp = Path(tmpdir)
        scan_root = tmp / "tree"
        staged_count, stage_error = stage_working_tree(ctx.root, scan_root)
        if stage_error is not None:
            return CheckResult(
                "FAIL",
                f"cannot stage the working tree for gitleaks: {stage_error}",
                setup_error=True,
            )
        if staged_count == 0:
            return CheckResult(
                "FAIL",
                "gitleaks: 0 working-tree files staged; failing closed",
                setup_error=True,
            )
        report = tmp / "report.json"
        outcome = run_cmd(
            [
                executable,
                "dir",
                # Scan the explicit cwd with a relative source so gitleaks reports
                # repo-relative paths; absolute paths stop matching path allowlists.
                ".",
                "--config",
                str(config),
                "-v",
                "--no-banner",
                "--redact=100",
                "--exit-code",
                "1",
                "--report-format",
                "json",
                "--report-path",
                str(report),
            ],
            cwd=scan_root,
            timeout=SCAN_TIMEOUT_SECS,
        )
        if outcome.setup_error:
            return CheckResult("FAIL", outcome.stderr, setup_error=True)
        if outcome.returncode == 0:
            return CheckResult("PASS", f"gitleaks: 0 leaks ({staged_count} files)")
        if outcome.returncode == 1:
            leaks = _leak_lines(report)
            if leaks is None:
                return CheckResult(
                    "FAIL",
                    "gitleaks reported leaks but its JSON report was unreadable",
                    failure_lines(outcome),
                )
            if not leaks:
                return CheckResult(
                    "FAIL",
                    "gitleaks exited 1 but its JSON report contains no findings",
                    failure_lines(outcome),
                )
            return CheckResult(
                "FAIL", f"gitleaks: {len(leaks)} leak(s) found", leaks[:25]
            )
        detail = (
            outcome.timeout_detail
            if outcome.timed_out
            else f"gitleaks failed to run (exit {outcome.returncode})"
        )
        return CheckResult("FAIL", detail, failure_lines(outcome))
