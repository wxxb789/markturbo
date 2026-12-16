"""LF / EOL hygiene guard over tracked files via ``git ls-files --eol`` plus raw CR scan."""

from __future__ import annotations

import subprocess
from pathlib import Path

from .proc import creation_flags, run_cmd
from .result import CheckContext, CheckResult

GIT_TIMEOUT_SECS = 120.0

# Paths intentionally storing non-LF or raw captured bytes (matching .gitattributes).
EXCLUDED_PREFIXES: tuple[str, ...] = (
    "fixtures/",
    "docs/evidence/",
)

# Known binary extensions skipped without invoking git cat-file on `i/-text`.
BINARY_EXTENSIONS: frozenset[str] = frozenset(
    {
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".ico",
        ".icns",
        ".webp",
        ".ttf",
        ".otf",
        ".woff",
        ".woff2",
        ".zip",
        ".gz",
        ".tar",
        ".7z",
        ".pdf",
        ".exe",
        ".dll",
        ".so",
        ".dylib",
        ".wasm",
    }
)


def _is_excluded(relpath: str, attr: str) -> bool:
    normalized = relpath.replace("\\", "/")
    if any(normalized.startswith(prefix) for prefix in EXCLUDED_PREFIXES):
        return True
    if Path(normalized).suffix.lower() in BINARY_EXTENSIONS:
        return True
    # Explicit `-text` or `binary` attribute in .gitattributes marks non-normalized assets.
    tokens = attr.split()
    return "-text" in tokens or "binary" in tokens


def _read_index_bytes(root: Path, relpath: str) -> bytes | None:
    """Read raw staged blob bytes for ``relpath`` without CR/LF normalization."""
    completed = subprocess.run(
        ["git", "cat-file", "-p", f":{relpath}"],
        cwd=root,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        timeout=GIT_TIMEOUT_SECS,
        creationflags=creation_flags(),
        check=False,
    )
    return completed.stdout if completed.returncode == 0 else None


def scan_eol(root: Path) -> tuple[list[str], int, str | None]:
    """Check tracked text files via ``git ls-files --eol`` and raw ``\\r`` bytes on disk."""
    outcome = run_cmd(["git", "ls-files", "--eol", "-z"], cwd=root, timeout=GIT_TIMEOUT_SECS)
    if outcome.setup_error:
        return [], 0, outcome.stderr
    if outcome.returncode != 0:
        detail = (
            outcome.timeout_detail
            if outcome.timed_out
            else f"git ls-files --eol -z failed (exit {outcome.returncode})"
        )
        return [], 0, detail

    findings: list[str] = []
    scanned = 0
    for raw_line in outcome.stdout.split("\0"):
        if not raw_line or "\t" not in raw_line:
            continue
        meta, relpath = raw_line.split("\t", 1)
        parts = meta.split()
        if len(parts) < 2:
            continue
        index_eol = parts[0]
        work_eol = parts[1]
        attr = " ".join(parts[2:])
        attr = attr.removeprefix("attr/")

        if _is_excluded(relpath, attr):
            continue

        # Git's heuristic classifies bare-CR text files as `i/-text` even without a
        # binary gitattribute or NUL byte. Distinguish genuine binaries (NUL byte)
        # from bare-CR text by inspecting the staged blob before skipping.
        if index_eol == "i/-text":
            index_bytes = _read_index_bytes(root, relpath)
            if index_bytes is None or b"\x00" in index_bytes[:8192]:
                continue
            if b"\r" in index_bytes:
                scanned += 1
                findings.append(f"{relpath}: index contains raw CR (0x0d) byte")
                continue

        scanned += 1
        flagged = False
        if index_eol not in {"i/lf", "i/none", "i/-text"}:
            findings.append(f"{relpath}: index EOL is {index_eol} (expected i/lf or i/none)")
            flagged = True

        target = root / relpath
        # Skip working-tree checks when a tracked file is absent on disk (`w/`).
        work_absent = work_eol == "w/" or not target.exists()
        if not work_absent and work_eol not in {"w/lf", "w/none", "w/-text"}:
            findings.append(
                f"{relpath}: working-tree EOL is {work_eol} (expected w/lf or w/none)"
            )
            flagged = True

        # Raw CR scan catches bare '\r' and single-line files (`i/none`) containing CR.
        # Also inspects `w/-text` files whose index is text (`i/lf`/`i/none`) so a
        # bare CR in the working tree cannot masquerade as binary to skip the guard.
        if not flagged and not work_absent:
            if target.is_file() and not target.is_symlink():
                data = target.read_bytes()
                if b"\x00" not in data[:8192] and b"\r" in data:
                    findings.append(f"{relpath}: contains raw CR (0x0d) byte")

    return findings, scanned, None


def run(ctx: CheckContext) -> CheckResult:
    findings, scanned, error = scan_eol(ctx.root)
    if error is not None:
        return CheckResult("FAIL", f"EOL hygiene scan failed: {error}", setup_error=True)
    if scanned == 0:
        return CheckResult("FAIL", "no tracked text files found to scan for EOL", setup_error=True)
    if findings:
        return CheckResult(
            "FAIL",
            f"EOL hygiene: {len(findings)} violation(s) across {scanned} text file(s)",
            tuple(findings[:25]),
        )
    return CheckResult("PASS", f"EOL hygiene: {scanned} tracked text file(s) clean (LF only)")
