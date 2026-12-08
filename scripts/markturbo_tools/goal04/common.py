"""Goal 04 shared constants, schema primitives, and host/source metadata."""

from __future__ import annotations

import hashlib
import json
import math
import os
import platform
import re
import shutil
import subprocess
import sys
from dataclasses import dataclass
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import TypeGuard


REPO = Path(__file__).resolve().parents[3]
STARTUP_TRACE_SCHEMA = "markturbo-startup-v1"
STARTUP_QUIET_SCHEMA = "markturbo-goal-04-quiet-v1"
STARTUP_BUILD_SCHEMA = "markturbo-goal-04-build-v1"
STARTUP_THRESHOLD_SCHEMA = "markturbo-goal-04-threshold-v1"
STARTUP_EVIDENCE_SCHEMA = "markturbo-goal-04-startup-v1"
MODEL_FIRST_USE_EVIDENCE_SCHEMA = "markturbo-goal-04-model-first-use-v1"
MODEL_TRANSPORT_DECISION_SCHEMA = "markturbo-goal-04-decision-v1"
GOAL04_TARGET = "x86_64-pc-windows-msvc"
QUIET_EVIDENCE_MAX_AGE = timedelta(minutes=5)
MAX_INPUT_EVIDENCE_BYTES = 1024 * 1024
SHA256_PATTERN = re.compile(r"[0-9a-f]{64}")
STARTUP_TRACE_EVENTS = (
    "process_started",
    "initial_state_ready",
    "first_frame_painted",
    "first_input_handled",
)
EVIDENCE_VARIANT_LABELS = {"full", "no-model", "bare", "opt-3", "opt-s"}
PATH_ARGUMENTS = {
    "--app-build-evidence",
    "--app-exe",
    "--compare",
    "--compare-build-evidence",
    "--build-evidence",
    "--evidence",
    "--exe",
    "--fresh-profile-evidence",
    "--font-dir",
    "--log",
    "--open",
    "--out",
    "--quiet-evidence",
    "--target-dir",
    "--threshold-evidence",
    "--warm-evidence",
}
MODEL_TRANSPORT_DECISIONS = (
    "keep in-process",
    "isolate in a worker",
    "investigate upstream",
    "reject",
)
MODEL_ATTRIBUTION_PACKAGES = (
    "genai",
    "reqwest",
    "rustls",
    "tokio",
    "hyper",
    "tokio-rustls",
)
STARTUP_MILESTONE_FIELDS = (
    "process_created_ms",
    "process_started_ms",
    "initial_state_ready_ms",
    "window_visible_ms",
    "first_frame_painted_ms",
    "first_input_handled_ms",
)
STARTUP_IDLE_FIELDS = (
    "idle_working_set_mb",
    "idle_private_mb",
    "peak_working_set_mb",
    "page_faults",
    "threads",
)
STARTUP_COMPARISON_FIELDS = STARTUP_MILESTONE_FIELDS + STARTUP_IDLE_FIELDS


@dataclass(frozen=True)
class StartupTraceEvent:
    counter: int
    frequency: int
    detail: str | None = None


@dataclass(frozen=True)
class StartupSample:
    process_created_ms: float
    process_started_ms: float
    initial_state_ready_ms: float
    window_visible_ms: float
    first_frame_painted_ms: float
    first_input_handled_ms: float
    initial_state: str
    idle_working_set_mb: float
    idle_private_mb: float
    peak_working_set_mb: float
    page_faults: int
    threads: int

    def evidence(self) -> dict[str, float | str]:
        return {
            "process_created_ms": self.process_created_ms,
            "process_started_ms": self.process_started_ms,
            "initial_state_ready_ms": self.initial_state_ready_ms,
            "window_visible_ms": self.window_visible_ms,
            "first_frame_painted_ms": self.first_frame_painted_ms,
            "first_input_handled_ms": self.first_input_handled_ms,
            "initial_state": self.initial_state,
            "idle_working_set_mb": self.idle_working_set_mb,
            "idle_private_mb": self.idle_private_mb,
            "peak_working_set_mb": self.peak_working_set_mb,
            "page_faults": self.page_faults,
            "threads": self.threads,
        }


@dataclass(frozen=True)
class Goal04BuildVariant:
    artifact_kind: str
    target_name: str
    no_default_features: bool
    opt_level: str
    model_transport: bool
    role: str


GOAL04_BUILD_VARIANTS = {
    "full": Goal04BuildVariant("application", "markturbo", False, "3", True, "decision"),
    "no-model": Goal04BuildVariant(
        "application", "markturbo", True, "3", False, "decision"
    ),
    "bare": Goal04BuildVariant(
        "application", "markturbo-gpui-shell", True, "3", False, "diagnostic"
    ),
    "opt-3": Goal04BuildVariant(
        "application", "markturbo", False, "3", True, "diagnostic"
    ),
    "opt-s": Goal04BuildVariant(
        "application", "markturbo", False, "s", True, "diagnostic"
    ),
    "model-first-use": Goal04BuildVariant(
        "test", "model_first_use_cost", False, "3", True, "baseline"
    ),
}


def repo_root() -> Path:
    pkg = sys.modules.get(__package__ or "")
    return pkg.REPO if pkg is not None and hasattr(pkg, "REPO") else REPO


def _git_value(*args: str) -> str:
    result = subprocess.run(
        ["git", *args], cwd=repo_root(), capture_output=True, text=True, check=True
    )
    return result.stdout.strip()


def source_state() -> dict[str, object]:
    root = repo_root()
    digest = hashlib.sha256()
    diff = subprocess.run(
        ["git", "diff", "--binary", "HEAD"],
        cwd=root,
        capture_output=True,
        check=True,
    ).stdout
    digest.update(diff)
    untracked = subprocess.run(
        ["git", "ls-files", "--others", "--exclude-standard", "-z"],
        cwd=root,
        capture_output=True,
        check=True,
    ).stdout.split(b"\0")
    untracked = sorted(path for path in untracked if path)
    for raw_path in untracked:
        path = root / os.fsdecode(raw_path)
        digest.update(raw_path)
        digest.update(b"\0")
        digest.update(path.read_bytes())
    dirty = bool(diff or untracked)
    return {
        "revision": _git_value("rev-parse", "HEAD"),
        "dirty": dirty,
        "worktree_sha256": digest.hexdigest() if dirty else None,
    }


def read_evidence_object(path: Path) -> dict[str, object]:
    try:
        if path.stat().st_size > MAX_INPUT_EVIDENCE_BYTES:
            raise ValueError("evidence file exceeds the 1 MiB limit")
        value = json.loads(path.read_text(encoding="utf-8"))
    except OSError as error:
        raise ValueError("could not read evidence file") from error
    except json.JSONDecodeError as error:
        raise ValueError("evidence file is not valid JSON") from error
    if not isinstance(value, dict):
        raise ValueError("evidence root must be a JSON object")
    return value


def require_distinct_output_path(output: Path, *inputs: Path | None) -> None:
    output = output.resolve()
    if any(path is not None and path.resolve() == output for path in inputs):
        raise ValueError("evidence output path must differ from every input and executable")


def finite_number(value: object) -> TypeGuard[int | float]:
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
    )


def is_exact_int(value: object) -> TypeGuard[int]:
    return isinstance(value, int) and not isinstance(value, bool)


def safe_metadata_text(value: object) -> bool:
    return (
        isinstance(value, str)
        and 0 < len(value) <= 256
        and value.isprintable()
        and "\\" not in value
        and "/" not in value
    )


def validate_safe_command_list(value: object, message: str) -> None:
    if (
        not isinstance(value, list)
        or not value
        or not all(safe_metadata_text(part) for part in value)
    ):
        raise ValueError(message)


def parse_evidence_time(value: object, field: str) -> datetime:
    if not isinstance(value, str):
        raise ValueError(f"{field} must be an ISO 8601 timestamp")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        raise ValueError(f"{field} must be an ISO 8601 timestamp") from None
    if parsed.tzinfo is None:
        raise ValueError(f"{field} must include a UTC offset")
    return parsed.astimezone(UTC)


def validate_source_state(value: object) -> None:
    if not isinstance(value, dict) or set(value) != {
        "revision",
        "dirty",
        "worktree_sha256",
    }:
        raise ValueError("invalid source state")
    revision = value.get("revision")
    dirty = value.get("dirty")
    worktree = value.get("worktree_sha256")
    if (
        not isinstance(revision, str)
        or re.fullmatch(r"[0-9a-f]{40}", revision) is None
        or not isinstance(dirty, bool)
        or (
            dirty
            and (not isinstance(worktree, str) or SHA256_PATTERN.fullmatch(worktree) is None)
        )
        or (not dirty and worktree is not None)
    ):
        raise ValueError("invalid source state")


def validate_fingerprint(value: object, field: str = "executable") -> None:
    if not isinstance(value, dict) or set(value) != {"byte_count", "sha256"}:
        raise ValueError(f"invalid {field} fingerprint")
    byte_count = value.get("byte_count")
    sha256 = value.get("sha256")
    if (
        not is_exact_int(byte_count)
        or byte_count <= 0
        or not isinstance(sha256, str)
        or SHA256_PATTERN.fullmatch(sha256) is None
    ):
        raise ValueError(f"invalid {field} fingerprint")


def validate_pe_sections(value: object) -> None:
    if not isinstance(value, list) or not 1 <= len(value) <= 96:
        raise ValueError("invalid PE section evidence")
    for section in value:
        if (
            not isinstance(section, dict)
            or set(section) != {"name", "virtual_size", "raw_size", "characteristics"}
            or not isinstance(section.get("name"), str)
            or re.fullmatch(r"[.A-Za-z0-9_$-]{1,8}", section["name"]) is None
            or any(
                not is_exact_int(section.get(field)) or section[field] < 0
                for field in ("virtual_size", "raw_size", "characteristics")
            )
        ):
            raise ValueError("invalid PE section evidence")


def validate_goal04_host_context(value: object) -> None:
    if not isinstance(value, dict) or set(value) != {"environment", "hardware"}:
        raise ValueError("invalid Goal 04 host context")
    environment = value.get("environment")
    hardware = value.get("hardware")
    if not isinstance(environment, dict) or set(environment) != {
        "platform",
        "windows_major",
        "windows_minor",
        "windows_build",
        "architecture",
        "native_machine_code",
        "python_pointer_bits",
        "wts_state",
        "active_console_session_id",
        "harness_is_console_session",
        "input_desktop",
        "thread_desktop",
        "harness_process",
    }:
        raise ValueError("invalid Goal 04 environment context")
    if (
        environment.get("platform") != "Windows 11"
        or environment.get("architecture") != "x86_64"
        or environment.get("python_pointer_bits") != 64
        or environment.get("wts_state") != "WTSActive"
        or not all(
            is_exact_int(environment.get(name))
            for name in (
                "windows_major",
                "windows_minor",
                "windows_build",
                "native_machine_code",
            )
        )
        or not isinstance(environment.get("harness_is_console_session"), bool)
        or not safe_metadata_text(environment.get("input_desktop"))
        or not safe_metadata_text(environment.get("thread_desktop"))
    ):
        raise ValueError("invalid Goal 04 environment context")
    active_console = environment.get("active_console_session_id")
    if active_console is not None and not is_exact_int(active_console):
        raise ValueError("invalid Goal 04 environment context")
    process = environment.get("harness_process")
    if not isinstance(process, dict) or set(process) != {
        "session_id",
        "integrity_rid",
        "integrity",
    }:
        raise ValueError("invalid Goal 04 process context")
    if (
        not is_exact_int(process.get("session_id"))
        or not is_exact_int(process.get("integrity_rid"))
        or not safe_metadata_text(process.get("integrity"))
    ):
        raise ValueError("invalid Goal 04 process context")
    if not isinstance(hardware, dict) or set(hardware) != {
        "processor",
        "logical_processors",
        "gpu",
    }:
        raise ValueError("invalid Goal 04 hardware context")
    gpu = hardware.get("gpu")
    if (
        not safe_metadata_text(hardware.get("processor"))
        or not is_exact_int(hardware.get("logical_processors"))
        or hardware["logical_processors"] <= 0
        or not isinstance(gpu, list)
        or not 1 <= len(gpu) <= 8
        or not all(safe_metadata_text(name) for name in gpu)
    ):
        raise ValueError("invalid Goal 04 hardware context")


def safe_command() -> list[str]:
    command: list[str] = []
    redact_next = False
    for index, arg in enumerate(sys.argv):
        if redact_next:
            command.append("<redacted-path>")
            redact_next = False
            continue
        matching = next(
            (flag for flag in PATH_ARGUMENTS if arg.startswith(f"{flag}=")), None
        )
        if matching is not None:
            command.append(f"{matching}=<redacted-path>")
            continue
        command.append(Path(arg).name if index == 0 else arg)
        redact_next = arg in PATH_ARGUMENTS
    return command


def rust_target() -> str:
    rustc = shutil.which("rustc")
    if rustc is None:
        fallback = Path.home() / ".cargo" / "bin" / "rustc.exe"
        rustc = str(fallback) if fallback.is_file() else None
    if rustc is None:
        return "unknown"
    result = subprocess.run(
        [rustc, "-vV"], capture_output=True, text=True, check=False
    )
    for line in result.stdout.splitlines():
        if line.startswith("host: "):
            return line.removeprefix("host: ")
    return "unknown"


def gpu_names() -> list[str]:
    pwsh = shutil.which("pwsh")
    if pwsh is None:
        return ["unavailable"]
    result = subprocess.run(
        [
            pwsh,
            "-NoProfile",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object -ExpandProperty Name",
        ],
        capture_output=True,
        text=True,
        timeout=15,
        check=False,
    )
    names = [line.strip() for line in result.stdout.splitlines() if line.strip()]
    return names or ["unavailable"]


def goal04_host_context() -> dict[str, object]:
    from ..native.lifecycle import environment_preflight

    _, _, environment = environment_preflight()
    return {
        "environment": environment,
        "hardware": {
            "processor": os.environ.get("PROCESSOR_IDENTIFIER", platform.processor()),
            "logical_processors": os.cpu_count(),
            "gpu": gpu_names(),
        },
    }
