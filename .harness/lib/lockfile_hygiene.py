"""Lockfile hygiene guard: reject leaked corporate feeds and SHA-1 integrity hashes."""

from __future__ import annotations

import re
from pathlib import Path

from .result import CheckContext, CheckResult
from .worktree import list_working_tree_paths

FEED_HOST = re.compile(
    rb"""
    (?<![a-z0-9_.-])
    (?:[a-z0-9_-]+\.)*
    (?:
        pkgs\.(?:visualstudio|dev\.azure)\.com
        | [a-z0-9_-]*packagefeedproxy[a-z0-9_-]*(?:\.[a-z0-9_-]+)*
        | (?:visualstudio\.com|dev\.azure\.com)
          (?=(?::[0-9]+)?/(?:[^\s"'<>?#]*/)?_packaging(?:[/\s"'<>?#]|$))
    )
    (?![a-z0-9_-]|\.[a-z0-9_-])
    """,
    re.IGNORECASE | re.VERBOSE,
)

SHA1_INTEGRITY = re.compile(rb"sha1-[A-Za-z0-9+/=]{8,}")

LOCKFILE_NAMES = frozenset(
    {
        "uv.lock",
        "Cargo.lock",
        "pnpm-lock.yaml",
        "package-lock.json",
        "packages.lock.json",
    }
)


def scan_lockfiles(root: Path) -> tuple[list[str], int, str | None]:
    """Scan tracked + non-ignored lockfiles for corporate feeds and sha1- hashes."""
    paths, error = list_working_tree_paths(root)
    if error is not None:
        return [], 0, error
    lockfiles = [rel for rel in paths if Path(rel).name in LOCKFILE_NAMES]
    findings: list[str] = []
    scanned = 0
    for rel in lockfiles:
        target = root / rel
        if not target.is_file() or target.is_symlink():
            continue
        scanned += 1
        with target.open("rb") as handle:
            for number, line in enumerate(handle, start=1):
                for match in FEED_HOST.finditer(line):
                    findings.append(f"{rel}:{number}: corporate feed {match[0].decode('ascii')}")
                for match in SHA1_INTEGRITY.finditer(line):
                    findings.append(
                        f"{rel}:{number}: weak hash {match[0].decode('ascii', 'replace')}"
                    )
    return findings, scanned, None


def run(ctx: CheckContext) -> CheckResult:
    findings, scanned, error = scan_lockfiles(ctx.root)
    if error is not None:
        return CheckResult("FAIL", f"lockfile scan failed: {error}", setup_error=True)
    if scanned == 0:
        return CheckResult("FAIL", "no lockfiles found to scan", setup_error=True)
    if findings:
        return CheckResult(
            "FAIL",
            f"lockfile hygiene: {len(findings)} violation(s) across {scanned} lockfile(s)",
            tuple(findings[:25]),
        )
    return CheckResult("PASS", f"lockfile hygiene: {scanned} lockfile(s) clean")
