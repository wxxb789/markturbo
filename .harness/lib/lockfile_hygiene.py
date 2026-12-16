"""Lockfile hygiene guard: reject corporate feeds, non-public registries, and SHA-1 hashes."""

from __future__ import annotations

import re
from pathlib import Path
from urllib.parse import urlsplit

from .result import CheckContext, CheckResult
from .worktree import list_working_tree_paths

FEED_HOST = re.compile(
    rb"""
    (?<![a-z0-9_.-])
    (?:[a-z0-9_-]+\.)*
    (?:
        pkgs\.(?:visualstudio|dev\.azure)\.com
        | artifacts\.dev\.azure\.com
        | microsoft\.io
        | [a-z0-9_-]*packagefeedproxy[a-z0-9_-]*(?:\.[a-z0-9_-]+)*
        | [a-z0-9_-]*ms-feed[a-z0-9_-]*(?:\.[a-z0-9_-]+)*
        | (?:visualstudio\.com|dev\.azure\.com)
          (?=(?::[0-9]+)?/(?:[^\s"'<>?#]*/)?_packaging(?:[/\s"'<>?#]|$))
    )
    (?![a-z0-9_-]|\.[a-z0-9_-])
    """,
    re.IGNORECASE | re.VERBOSE,
)

SHA1_INTEGRITY = re.compile(rb"sha1-[A-Za-z0-9+/=]{8,}")
URL_LITERAL = re.compile(rb"https?://[^\s\"'<>)\]},]+", re.IGNORECASE)

# Public upstream registry prefixes permitted inside lockfiles.
ALLOWED_PUBLIC_REGISTRY_PREFIXES = (
    "https://pypi.org/simple",
    "https://files.pythonhosted.org",
    "https://crates.io",
    "https://static.crates.io",
    "https://index.crates.io",
    # Cargo.lock default crates.io index URL (written verbatim by Cargo):
    "https://github.com/rust-lang/crates.io-index",
)

LOCKFILE_NAMES = frozenset(
    {
        "uv.lock",
        "Cargo.lock",
        "pnpm-lock.yaml",
        "package-lock.json",
        "packages.lock.json",
    }
)


def _is_allowed_public_url(url: str) -> bool:
    parsed = urlsplit(url)
    if parsed.scheme.lower() != "https" or not parsed.netloc:
        return False
    normalized = f"{parsed.scheme.lower()}://{parsed.netloc.lower()}{parsed.path}"
    for prefix in ALLOWED_PUBLIC_REGISTRY_PREFIXES:
        if normalized == prefix or normalized.startswith(prefix + "/"):
            return True
    return False


def scan_lockfiles(root: Path) -> tuple[list[str], int, str | None]:
    """Scan tracked + non-ignored lockfiles for corporate feeds, private registries, and sha1-."""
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
                flagged_corporate = False
                for match in FEED_HOST.finditer(line):
                    flagged_corporate = True
                    findings.append(
                        f"{rel}:{number}: corporate feed {match[0].decode('ascii')}"
                    )
                if not flagged_corporate:
                    for match in URL_LITERAL.finditer(line):
                        url = match[0].decode("ascii", "replace")
                        if not _is_allowed_public_url(url):
                            findings.append(
                                f"{rel}:{number}: non-public registry URL {url}"
                            )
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
