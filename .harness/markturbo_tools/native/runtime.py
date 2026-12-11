"""Shared native acceptance primitives: errors, fingerprints, evidence
writing and validation, metrics, and the time and file helpers every native
harness uses.

The Windows platform and process surface lives in `win32`, the app page
object in `app`, and one run's lifecycle in `lifecycle`.
"""

from __future__ import annotations

import argparse
import contextlib
import contextvars
import ctypes
import ctypes.wintypes as wt
import datetime as dt
import hashlib
import json
import math
import os
import re
import struct
import sys
import time
from collections.abc import Callable, Iterator
from dataclasses import dataclass
from enum import IntEnum
from pathlib import Path
from typing import Any


SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
OUTCOME_RE = re.compile(r"^(PASS|FAIL|BLOCKED): ([A-Z0-9_]+)$")
REASON_CODE_RE = re.compile(r"^[A-Z0-9_]+$")
FAILURE_TYPE_RE = re.compile(r"^[A-Za-z_][A-Za-z0-9_]{0,127}$")
SAFE_FAILURE_TYPES = frozenset(
    {
        "AttributeError",
        "COMError",
        # Content-free byte-length relations of an editor read that never
        # matched (wait_editor_fingerprint).
        "EditorLonger",
        "EditorSameLength",
        "EditorShorter",
        "FileExistsError",
        # The same relations for a file that never held the expected bytes
        # (wait_file), or that could not be read at all.
        "FileLonger",
        "FileSameLength",
        "FileShorter",
        "FileUnreadable",
        "FileNotFoundError",
        "HarnessFailure",
        "ImportError",
        "IsADirectoryError",
        "KeyError",
        "NotADirectoryError",
        "OSError",
        "PermissionError",
        "RuntimeError",
        "TimeoutError",
        "TimeoutExpired",
        "TypeError",
        "UnknownError",
        "ValueError",
    }
)
INTEGRITY_NAMES = {
    "untrusted",
    "low",
    "medium",
    "medium-plus",
    "high",
    "system",
    "protected",
}


IMAGE_FILE_MACHINE_AMD64 = 0x8664
PE32_PLUS_MAGIC = 0x20B


class HarnessBlocked(RuntimeError):
    def __init__(
        self,
        code: str,
        detail: str = "",
        diagnostics: dict[str, int | bool] | None = None,
    ) -> None:
        super().__init__(code)
        self.code = code
        self.detail = detail
        self.diagnostics = diagnostics or {}


class HarnessFailure(RuntimeError):
    def __init__(
        self,
        code: str,
        detail: str = "",
        observations: dict[str, Any] | None = None,
    ) -> None:
        super().__init__(code)
        self.code = code
        self.detail = detail
        # Content-free facts for the failed case's evidence; the goal's own
        # contract validates their shape like any other observation.
        self.observations = observations or {}


class RunOutcome(IntEnum):
    """What a goal run reached; the value is the documented exit status.

    FAIL is a behavioural verdict, BLOCKED only says the environment kept a
    run from reaching one, so `worst` ranks FAIL over BLOCKED over PASS.
    """

    PASS = 0
    FAIL = 1
    BLOCKED = 2

    @classmethod
    def worst(cls, *outcomes: "RunOutcome") -> "RunOutcome":
        return max(outcomes, key=lambda outcome: {cls.PASS: 0, cls.BLOCKED: 1, cls.FAIL: 2}[outcome])


@dataclass(frozen=True)
class Fingerprint:
    byte_count: int
    sha256: str

    def evidence(self) -> dict[str, int | str]:
        return {"byte_count": self.byte_count, "sha256": self.sha256}


@dataclass(frozen=True)
class SecurityContext:
    session_id: int
    integrity_rid: int
    integrity_name: str

    def evidence(self) -> dict[str, int | str]:
        return {
            "session_id": self.session_id,
            "integrity_rid": self.integrity_rid,
            "integrity": self.integrity_name,
        }


def elapsed_ms(started: float) -> float:
    """Milliseconds since `started` (a `time.perf_counter()` reading), rounded to microseconds."""
    return round((time.perf_counter() - started) * 1000, 3)


def utc_now() -> str:
    return dt.datetime.now(dt.timezone.utc).isoformat(timespec="milliseconds").replace(
        "+00:00", "Z"
    )


def complete_evidence(
    evidence: dict[str, Any], status: str, required_case_ids: tuple[str, ...]
) -> None:
    evidence["status"] = status
    evidence["completed_at_utc"] = utc_now()
    cases = evidence["cases"]
    evidence["summary"] = {
        "required_case_count": len(required_case_ids),
        "passed_case_count": sum(case["status"] == "PASS" for case in cases),
        "blocked_case_count": sum(case["status"] == "BLOCKED" for case in cases),
        "failed_case_count": sum(case["status"] == "FAIL" for case in cases),
        "not_run_case_count": sum(case["status"] == "NOT_RUN" for case in cases),
    }


def write_evidence(
    path: Path,
    evidence: dict[str, Any],
    validator: Callable[[dict[str, Any]], None],
) -> None:
    validator(evidence)
    path = path.resolve()
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    try:
        with temporary.open("w", encoding="utf-8", newline="\n") as handle:
            json.dump(evidence, handle, indent=2, sort_keys=True, ensure_ascii=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def fingerprint_bytes(value: bytes) -> Fingerprint:
    return Fingerprint(len(value), hashlib.sha256(value).hexdigest())


def fingerprint_text(value: str) -> Fingerprint:
    return fingerprint_bytes(value.encode("utf-8"))


GENERIC_READ = 0x80000000
FILE_SHARE_READ = 0x00000001
FILE_SHARE_WRITE = 0x00000002
FILE_SHARE_DELETE = 0x00000004
OPEN_EXISTING = 3
FILE_ATTRIBUTE_NORMAL = 0x00000080
INVALID_HANDLE_VALUE = ctypes.c_void_p(-1).value


def open_shared_for_read(path: Path) -> Any:
    """A binary reader of `path` that never blocks the app's own writes.

    Python's `open` withholds FILE_SHARE_DELETE, so while the harness reads a
    document the app's atomic save (`ReplaceFileW`, which renames over the
    path) fails with a sharing violation. This handle grants read, write and
    delete sharing; elsewhere than Windows `open` already shares them."""
    if sys.platform != "win32":
        return path.open("rb")
    import msvcrt

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.CreateFileW.argtypes = [
        wt.LPCWSTR, wt.DWORD, wt.DWORD, wt.LPVOID, wt.DWORD, wt.DWORD, wt.HANDLE,
    ]
    kernel32.CreateFileW.restype = wt.HANDLE
    kernel32.CloseHandle.argtypes = [wt.HANDLE]
    kernel32.CloseHandle.restype = wt.BOOL
    handle = kernel32.CreateFileW(
        str(path),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        None,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        None,
    )
    if handle is None or handle == INVALID_HANDLE_VALUE:
        error = ctypes.get_last_error()
        raise OSError(None, ctypes.FormatError(error).strip(), str(path), error)
    try:
        descriptor = msvcrt.open_osfhandle(handle, os.O_RDONLY | os.O_BINARY)
    except OSError:
        kernel32.CloseHandle(handle)
        raise
    return os.fdopen(descriptor, "rb")


def sha256_file(path: Path) -> Fingerprint:
    digest = hashlib.sha256()
    byte_count = 0
    with open_shared_for_read(path) as handle:
        while chunk := handle.read(1024 * 1024):
            byte_count += len(chunk)
            digest.update(chunk)
    return Fingerprint(byte_count, digest.hexdigest())


def artifact_contains(path: Path, patterns: tuple[bytes, ...]) -> bytes | None:
    """Find a sensitive byte sequence while keeping only a chunk boundary tail."""
    overlap = max(len(pattern) for pattern in patterns) - 1
    tail = b""
    with path.open("rb") as handle:
        while chunk := handle.read(1024 * 1024):
            value = tail + chunk
            for pattern in patterns:
                if pattern in value:
                    return pattern
            tail = value[-overlap:] if overlap else b""
    return None


def normalize_expected_hash(value: str) -> str:
    normalized = value.strip().lower()
    if not SHA256_RE.fullmatch(normalized):
        raise argparse.ArgumentTypeError("expected SHA-256 must be exactly 64 hex digits")
    return normalized


def executable_hash_failure(actual: str, expected: str) -> str | None:
    if not SHA256_RE.fullmatch(actual):
        return "EXECUTABLE_HASH_INVALID"
    if not SHA256_RE.fullmatch(expected):
        return "EXPECTED_HASH_INVALID"
    return None if actual == expected else "EXECUTABLE_HASH_MISMATCH"


def inspect_pe_bytes(data: bytes) -> dict[str, int | str]:
    if len(data) < 0x40 or data[:2] != b"MZ":
        raise ValueError("missing DOS header")
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    if pe_offset > len(data) - 26 or data[pe_offset : pe_offset + 4] != b"PE\0\0":
        raise ValueError("missing PE header")
    machine = struct.unpack_from("<H", data, pe_offset + 4)[0]
    optional_size = struct.unpack_from("<H", data, pe_offset + 20)[0]
    if optional_size < 2 or pe_offset + 24 + optional_size > len(data):
        raise ValueError("truncated optional header")
    optional_magic = struct.unpack_from("<H", data, pe_offset + 24)[0]
    if machine != IMAGE_FILE_MACHINE_AMD64 or optional_magic != PE32_PLUS_MAGIC:
        raise ValueError("executable is not AMD64 PE32+")
    return {
        "format": "PE32+",
        "machine": "x86_64",
        "machine_code": machine,
        "optional_magic": optional_magic,
    }


def inspect_pe(path: Path) -> dict[str, int | str]:
    with path.open("rb") as handle:
        header = handle.read(1024 * 1024)
    return inspect_pe_bytes(header)


def inspect_pe_sections(path: Path) -> list[dict[str, int | str]]:
    with path.open("rb") as handle:
        data = handle.read(1024 * 1024)
    inspect_pe_bytes(data)
    pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
    section_count = struct.unpack_from("<H", data, pe_offset + 6)[0]
    optional_size = struct.unpack_from("<H", data, pe_offset + 20)[0]
    table = pe_offset + 24 + optional_size
    if section_count == 0 or table + section_count * 40 > len(data):
        raise ValueError("truncated PE section table")
    sections: list[dict[str, int | str]] = []
    for index in range(section_count):
        offset = table + index * 40
        name = data[offset : offset + 8].split(b"\0", 1)[0].decode("ascii")
        sections.append(
            {
                "name": name,
                "virtual_size": struct.unpack_from("<I", data, offset + 8)[0],
                "raw_size": struct.unpack_from("<I", data, offset + 16)[0],
                "characteristics": struct.unpack_from("<I", data, offset + 36)[0],
            }
        )
    return sections


def platform_preflight_failure(
    system: str,
    windows_major: int,
    windows_build: int,
    native_machine: str,
    pointer_bits: int,
) -> str | None:
    if system != "Windows":
        return "WINDOWS_REQUIRED"
    if windows_major != 10 or windows_build < 22000:
        return "WINDOWS_11_REQUIRED"
    if native_machine.lower() not in {"amd64", "x86_64"} or pointer_bits != 64:
        return "WINDOWS_X64_REQUIRED"
    return None


def security_context_failure(parent: SecurityContext, child: SecurityContext) -> str | None:
    if parent.session_id != child.session_id:
        return "PROCESS_SESSION_MISMATCH"
    if parent.integrity_rid != child.integrity_rid:
        return "PROCESS_INTEGRITY_MISMATCH"
    return None


def parse_outcome_line(line: str) -> tuple[str, str]:
    match = OUTCOME_RE.fullmatch(line.strip())
    if match is None:
        raise ValueError("invalid harness outcome line")
    return match.group(1), match.group(2)


def safe_exception_name(error: BaseException) -> str:
    """Return only a type name; exception strings can contain UI document text."""
    name = type(error).__name__
    return name if FAILURE_TYPE_RE.fullmatch(name) else "UnknownError"


def safe_failure_type(error: HarnessFailure) -> str:
    candidate = error.detail or safe_exception_name(error)
    return candidate if candidate in SAFE_FAILURE_TYPES else safe_exception_name(error)


def write_durable(path: Path, value: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("wb") as handle:
        handle.write(value)
        handle.flush()
        os.fsync(handle.fileno())


def wait_until(
    predicate: Callable[[], Any],
    timeout: float,
    timeout_code: str,
    interval: float = 0.05,
    *,
    clock: Callable[[], float] | None = None,
    sleep: Callable[[float], None] | None = None,
) -> Any:
    clock = clock or time.perf_counter
    sleep = sleep or time.sleep
    deadline = clock() + timeout
    while clock() < deadline:
        try:
            result = predicate()
        except (HarnessBlocked, HarnessFailure):
            raise
        except Exception:
            result = None
        if result:
            return result
        sleep(interval)
    raise HarnessFailure(timeout_code)


# The integer counters a goal run's `metrics` evidence carries.
METRIC_COUNTERS = (
    "editor_reads",
    "copy_resends",
    "clipboard_retries",
    "foreground_recoveries",
    "uia_queries",
)


class RunMetrics:
    """Content-free cost of one goal run: each phase's wall time (in the order
    the phases ended, a nested phase before its parent) and the counters of
    the harness's costly or recovering steps."""

    def __init__(self) -> None:
        self.phase_timings: list[dict[str, Any]] = []
        self.counters = dict.fromkeys(METRIC_COUNTERS, 0)

    def evidence(self) -> dict[str, Any]:
        return {
            "phase_timings": [dict(timing) for timing in self.phase_timings],
            "counters": dict(self.counters),
        }


_ACTIVE_METRICS: contextvars.ContextVar[RunMetrics | None] = contextvars.ContextVar(
    "markturbo_native_metrics", default=None
)


def count(counter: str) -> None:
    """Add one to the running goal's `counter`; nothing outside a goal run."""
    metrics = _ACTIVE_METRICS.get()
    if metrics is not None:
        metrics.counters[counter] += 1


@contextlib.contextmanager
def phase(prefix: str) -> Iterator[None]:
    """Prefix every failure raised inside one phase of a merged session with
    the phase's name, so a shared helper's code stays locatable. A code that
    already carries the prefix is left alone; BLOCKED is the environment's,
    not the phase's, and passes through unchanged. The running goal records
    the phase's wall time whatever its outcome."""
    started = time.perf_counter()
    try:
        yield
    except HarnessFailure as error:
        if error.code.startswith(f"{prefix}_"):
            raise
        raise HarnessFailure(
            f"{prefix}_{error.code}", error.detail, error.observations
        ) from None
    finally:
        metrics = _ACTIVE_METRICS.get()
        if metrics is not None:
            metrics.phase_timings.append({"phase": prefix, "ms": elapsed_ms(started)})


def mark_remaining_cases(
    evidence: dict[str, Any], start_index: int, status: str, reason_code: str
) -> None:
    for case in evidence["cases"][start_index:]:
        if case["status"] == "NOT_RUN":
            case["status"] = status
            case["reason_code"] = reason_code
            if status != "NOT_RUN":
                case["duration_ms"] = 0.0


def finite_nonnegative(value: Any) -> bool:
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
        and value >= 0
    )


def validate_fingerprint(value: Any) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise ValueError("missing fingerprint evidence")
    byte_count = value.get("byte_count")
    digest = value.get("sha256")
    if not isinstance(byte_count, int) or isinstance(byte_count, bool) or byte_count < 0:
        raise ValueError("invalid fingerprint byte count")
    if not isinstance(digest, str) or not SHA256_RE.fullmatch(digest):
        raise ValueError("invalid fingerprint SHA-256")
    return value


def validate_process_context(value: Any) -> dict[str, Any]:
    if not isinstance(value, dict):
        raise ValueError("missing process context evidence")
    if not isinstance(value.get("session_id"), int) or value["session_id"] < 0:
        raise ValueError("invalid process session evidence")
    if not isinstance(value.get("integrity_rid"), int) or value["integrity_rid"] <= 0:
        raise ValueError("invalid process integrity evidence")
    if value.get("integrity") not in INTEGRITY_NAMES:
        raise ValueError("invalid process integrity name")
    return value


def validate_environment(value: dict[str, Any]) -> None:
    if not value:
        raise ValueError("PASS requires nonempty environment evidence")
    if (
        value.get("platform") != "Windows 11"
        or value.get("windows_major") != 10
        or not isinstance(value.get("windows_build"), int)
        or value["windows_build"] < 22000
    ):
        raise ValueError("PASS requires Windows 11 build 22000 or newer")
    if (
        value.get("architecture") != "x86_64"
        or value.get("native_machine_code") != IMAGE_FILE_MACHINE_AMD64
        or value.get("python_pointer_bits") != 64
    ):
        raise ValueError("PASS requires x64 OS and Python process evidence")
    if value.get("wts_state") != "WTSActive":
        raise ValueError("PASS requires WTSActive evidence")
    for key in ("input_desktop", "thread_desktop"):
        if not isinstance(value.get(key), str) or not value[key].strip():
            raise ValueError("PASS requires nonempty desktop evidence")
    if (
        value["input_desktop"].casefold() != "default"
        or value["thread_desktop"].casefold() != value["input_desktop"].casefold()
    ):
        raise ValueError("PASS requires the unlocked Default input desktop")


def require_true(observations: dict[str, Any], *keys: str) -> None:
    for key in keys:
        if observations.get(key) is not True:
            raise ValueError(f"passed case requires true {key}")


__all__ = [
    "IMAGE_FILE_MACHINE_AMD64",
    "INTEGRITY_NAMES",
    "PE32_PLUS_MAGIC",
    "REASON_CODE_RE",
    "SAFE_FAILURE_TYPES",
    "SHA256_RE",
    "Fingerprint",
    "HarnessBlocked",
    "HarnessFailure",
    "METRIC_COUNTERS",
    "RunOutcome",
    "RunMetrics",
    "SecurityContext",
    "artifact_contains",
    "complete_evidence",
    "count",
    "elapsed_ms",
    "executable_hash_failure",
    "finite_nonnegative",
    "fingerprint_bytes",
    "fingerprint_text",
    "inspect_pe",
    "inspect_pe_bytes",
    "inspect_pe_sections",
    "mark_remaining_cases",
    "normalize_expected_hash",
    "parse_outcome_line",
    "phase",
    "platform_preflight_failure",
    "require_true",
    "safe_exception_name",
    "safe_failure_type",
    "security_context_failure",
    "sha256_file",
    "utc_now",
    "validate_environment",
    "validate_fingerprint",
    "validate_process_context",
    "wait_until",
    "write_durable",
    "write_evidence",
]
