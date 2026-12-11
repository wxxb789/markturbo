"""Subprocess plumbing shared by MarkTurbo harness checks (stdlib only).

Windows rules honored here: argv arrays only (never a shell), PATHEXT-aware
executable resolution, a hard deadline that kills the whole process tree with
``taskkill /T /F``, bounded 0.25s polling so Ctrl-C is delivered,
``CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP`` for console children, temp-file
stdio capture (so grandchildren inheriting handles cannot hang timeout
enforcement), ``MAX_CAPTURE_BYTES`` truncation, explicit refusal of ``.cmd`` /
``.bat`` shims, and CRLF->LF normalization.
"""

from __future__ import annotations

import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path

DEFAULT_CMD_TIMEOUT_SECS = 300.0
WAIT_POLL_INTERVAL_SECS = 0.25
MAX_CAPTURE_BYTES = 4_000_000
HEAD_KEEP_BYTES = 1_500_000
TAIL_KEEP_BYTES = 2_000_000


@dataclass(frozen=True)
class CmdOutcome:
    returncode: int | None
    stdout: str
    stderr: str
    setup_error: bool = False
    timed_out: bool = False
    timeout_detail: str = ""


def creation_flags() -> int:
    if sys.platform != "win32":
        return 0
    return subprocess.CREATE_NO_WINDOW | subprocess.CREATE_NEW_PROCESS_GROUP


def canonical_path(path: str | os.PathLike[str]) -> str:
    """Resolve 8.3 short names, junctions and ``..`` before any comparison."""
    return os.path.realpath(os.fspath(path))


def resolve_executable(name: str) -> str | None:
    """Resolve via full PATHEXT search (`shutil.which`), never ``name + '.exe'``.

    Do not follow symlinks on the final executable path: multicall proxies like
    ``cargo.exe -> rustup.exe`` and venv Python interpreters dispatch based on
    ``argv[0]``'s path/basename.
    """
    if os.path.isabs(name):
        if os.path.isfile(name):
            return os.path.abspath(name)
        found = shutil.which(name)
        return os.path.abspath(found) if found else None
    # Relative paths containing a directory separator (e.g. ".venv/bin/python"
    # or ".\\tool.exe"): resolve via abspath/PATHEXT without dereferencing
    # interpreter symlinks.
    if os.sep in name or (os.altsep and os.altsep in name):
        if os.path.isfile(name):
            return os.path.abspath(name)
        found = shutil.which(name)
        return os.path.abspath(found) if found else None
    found = shutil.which(name)
    if found is None and os.path.isfile(name):
        return os.path.abspath(name)
    return os.path.abspath(found) if found else None


def normalize_lines(text: str) -> list[str]:
    normalized = text.replace("\r\n", "\n").replace("\r", "\n")
    return [line for line in normalized.split("\n") if line.strip()]


def terminate_process_tree(proc: subprocess.Popen[bytes]) -> None:
    if sys.platform == "win32":
        taskkill = shutil.which("taskkill")
        if taskkill is not None:
            try:
                _ = subprocess.run(
                    [taskkill, "/PID", str(proc.pid), "/T", "/F"],
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                    timeout=10,
                    creationflags=subprocess.CREATE_NO_WINDOW,
                    check=False,
                )
            except (OSError, subprocess.TimeoutExpired):
                pass
        try:
            proc.kill()
        except OSError:
            pass
    else:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except OSError:
            try:
                proc.kill()
            except OSError:
                pass
    try:
        _ = proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass


def _read_temp_output(path: Path) -> str:
    size = path.stat().st_size
    with path.open("rb") as handle:
        if size > MAX_CAPTURE_BYTES:
            head_budget = min(HEAD_KEEP_BYTES, MAX_CAPTURE_BYTES // 2)
            tail_budget = min(TAIL_KEEP_BYTES, max(MAX_CAPTURE_BYTES - head_budget, 0))
            head = handle.read(head_budget)
            omitted = max(size - head_budget - tail_budget, 0)
            if tail_budget > 0:
                _ = handle.seek(-tail_budget, os.SEEK_END)
                tail = handle.read(tail_budget)
            else:
                tail = b""
            marker = (
                f"\n[captured output truncated: {size} bytes total, "
                f"{omitted} bytes omitted; showing first {len(head)} and last {len(tail)} bytes]\n"
            )
            return (
                head.decode("utf-8", errors="replace")
                + marker
                + tail.decode("utf-8", errors="replace")
            )
        return handle.read().decode("utf-8", errors="replace")


def _wait_for_process(
    proc: subprocess.Popen[bytes], cmd: Sequence[str], timeout: float
) -> int:
    deadline = time.monotonic() + timeout
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            rc = proc.poll()
            if rc is not None:
                return rc
            raise subprocess.TimeoutExpired(cmd, timeout)
        # Bounded slices keep Windows CPython's wait interruptible for Ctrl-C.
        try:
            return proc.wait(timeout=min(WAIT_POLL_INTERVAL_SECS, remaining))
        except subprocess.TimeoutExpired:
            if time.monotonic() >= deadline:
                raise subprocess.TimeoutExpired(cmd, timeout) from None


def run_cmd(
    argv: Sequence[str],
    cwd: Path,
    *,
    env: Mapping[str, str] | None = None,
    timeout: float = DEFAULT_CMD_TIMEOUT_SECS,
) -> CmdOutcome:
    if not argv:
        return CmdOutcome(None, "", "empty command argv", setup_error=True)
    cwd = Path(canonical_path(cwd))
    executable = resolve_executable(argv[0])
    if executable is None:
        return CmdOutcome(
            None,
            "",
            f"executable not found on PATH: {argv[0]}",
            setup_error=True,
        )

    # Refuse Windows batch shims: cmd.exe would break the no-shell guarantee and
    # re-quote argv on paths that contain spaces.
    if sys.platform == "win32" and Path(executable).suffix.lower() in (".cmd", ".bat"):
        return CmdOutcome(
            None,
            "",
            f"refusing Windows batch shim without shell: {executable}",
            setup_error=True,
        )

    cmd = [executable, *argv[1:]]
    # Temp files instead of pipes: a grandchild that inherits stdout cannot hang
    # deadline enforcement after the process tree is killed.
    with tempfile.TemporaryDirectory(
        prefix="markturbo-proc-", ignore_cleanup_errors=True
    ) as tmpdir:
        out_path = Path(tmpdir) / "stdout.txt"
        err_path = Path(tmpdir) / "stderr.txt"
        try:
            with out_path.open("wb") as out_f, err_path.open("wb") as err_f:
                child_env = dict(env) if env is not None else None
                if sys.platform == "win32":
                    proc = subprocess.Popen(
                        cmd,
                        cwd=str(cwd),
                        env=child_env,
                        stdin=subprocess.DEVNULL,
                        stdout=out_f,
                        stderr=err_f,
                        creationflags=creation_flags(),
                    )
                else:
                    proc = subprocess.Popen(
                        cmd,
                        cwd=str(cwd),
                        env=child_env,
                        stdin=subprocess.DEVNULL,
                        stdout=out_f,
                        stderr=err_f,
                        start_new_session=True,
                    )
                try:
                    rc = _wait_for_process(proc, cmd, timeout)
                except subprocess.TimeoutExpired:
                    terminate_process_tree(proc)
                    timeout_msg = f"command timed out after {timeout:g}s: {argv[0]}"
                    try:
                        stdout = _read_temp_output(out_path)
                        stderr = _read_temp_output(err_path)
                    except OSError as read_exc:
                        stdout = ""
                        stderr = f"failed to read output after timeout: {read_exc}"
                    combined_err = f"{timeout_msg}\n{stderr}".strip()
                    return CmdOutcome(
                        -1,
                        stdout,
                        combined_err,
                        timed_out=True,
                        timeout_detail=timeout_msg,
                    )
                except KeyboardInterrupt:
                    terminate_process_tree(proc)
                    raise
        except OSError as exc:
            return CmdOutcome(
                None, "", f"failed to launch {argv[0]}: {exc}", setup_error=True
            )
        try:
            stdout = _read_temp_output(out_path)
            stderr = _read_temp_output(err_path)
        except OSError as exc:
            # Fail closed: unreadable capture is a harness failure, never a pass.
            return CmdOutcome(
                None,
                "",
                f"failed to read captured output for {argv[0]}: {exc}",
                setup_error=True,
            )
        return CmdOutcome(rc, stdout, stderr)


def failure_lines(
    outcome: CmdOutcome, *, tail: bool = False, limit: int = 25
) -> tuple[str, ...]:
    lines = normalize_lines(f"{outcome.stdout}\n{outcome.stderr}")
    if outcome.timed_out:
        rest = [line for line in lines if line != outcome.timeout_detail]
        budget = max(limit - 1, 0)
        trimmed = rest[-budget:] if tail else rest[:budget]
        return (outcome.timeout_detail, *trimmed)
    return tuple(lines[-limit:] if tail else lines[:limit])
