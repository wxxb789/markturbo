"""The native acceptance lifecycle: preflight, run, persist and report.

`NativeSession` shares one executable binding, one environment sample and one
clipboard save across the goals of one invocation; `run_native_acceptance`
runs one goal's cases through the app page object in `app` and the Windows
surface in `win32`.
"""

from __future__ import annotations

import argparse
import contextvars
import copy
import ctypes
import os
import platform
import shutil
import sys
import tempfile
import time
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .app import NativeHarness
from .runtime import (
    Fingerprint,
    HarnessBlocked,
    HarnessFailure,
    IMAGE_FILE_MACHINE_AMD64,
    RunMetrics,
    SecurityContext,
    _ACTIVE_METRICS,
    complete_evidence,
    executable_hash_failure,
    inspect_pe,
    mark_remaining_cases,
    platform_preflight_failure,
    safe_exception_name,
    safe_failure_type,
    sha256_file,
    write_evidence,
)
from .win32 import (
    CLIPBOARD_SNAPSHOT_UNKNOWN,
    WTS_ACTIVE,
    Win32,
    clipboard_sequence_number,
    read_clipboard_text,
    read_clipboard_text_settled,
    remove_tree_with_retry,
    write_clipboard_text,
    write_clipboard_text_verified,
)


@dataclass(frozen=True)
class NativeRunPlan:
    """Goal-specific inputs for the shared native acceptance lifecycle."""

    required_case_ids: tuple[str, ...]
    workdir_prefix: str
    new_evidence: Callable[[str], dict[str, Any]]
    validate_evidence: Callable[[dict[str, Any]], None]
    preflight: Callable[[Path, str, dict[str, Any]], tuple["Win32", SecurityContext]]
    ui_types_loader: Callable[[], tuple[Any, ...]]
    harness_factory: Callable[..., "NativeHarness"]
    scenarios: Callable[["NativeHarness"], tuple[Callable[[], dict[str, Any]], ...]]
    finalize_evidence: Callable[[dict[str, Any]], None] | None = None


def environment_preflight() -> tuple[Win32, SecurityContext, dict[str, Any]]:
    if sys.platform != "win32":
        raise HarnessFailure("WINDOWS_REQUIRED")
    win32 = Win32()
    major, minor, build = win32.windows_version()
    native_machine = win32.native_machine()
    machine = "AMD64" if native_machine == IMAGE_FILE_MACHINE_AMD64 else f"0x{native_machine:04x}"
    if failure := platform_preflight_failure(
        platform.system(), major, build, machine, ctypes.sizeof(ctypes.c_void_p) * 8
    ):
        raise HarnessFailure(failure)
    parent = win32.security_context(os.getpid())
    if win32.wts_state(parent.session_id) != WTS_ACTIVE:
        raise HarnessBlocked("SESSION_NOT_ACTIVE")
    active_console = int(win32.kernel32.WTSGetActiveConsoleSessionId())
    input_name, thread_name = win32.input_desktop()
    environment = {
        "platform": "Windows 11",
        "windows_major": major,
        "windows_minor": minor,
        "windows_build": build,
        "architecture": "x86_64",
        "native_machine_code": native_machine,
        "python_pointer_bits": ctypes.sizeof(ctypes.c_void_p) * 8,
        "wts_state": "WTSActive",
        "active_console_session_id": None if active_console == 0xFFFFFFFF else active_console,
        "harness_is_console_session": active_console == parent.session_id,
        "input_desktop": input_name,
        "thread_desktop": thread_name,
        "harness_process": parent.evidence(),
    }
    return win32, parent, environment


def preflight(
    exe: Path,
    expected_hash: str,
    evidence: dict[str, Any],
    *,
    fingerprint: Fingerprint | None = None,
) -> tuple[Win32, SecurityContext]:
    """Bind the executable hash and prove the interactive environment.

    Inside `run_native_acceptance` this is the active `NativeSession`'s
    preflight: done once per session, its facts copied into every goal's
    evidence.
    """
    session = _ACTIVE_SESSION.get()
    if session is not None and fingerprint is None:
        return session.preflight(exe, expected_hash, evidence)
    return _preflight(exe, expected_hash, evidence, fingerprint)


def _preflight(
    exe: Path,
    expected_hash: str,
    evidence: dict[str, Any],
    fingerprint: Fingerprint | None = None,
) -> tuple[Win32, SecurityContext]:
    if not exe.is_file():
        raise HarnessFailure("EXECUTABLE_MISSING")
    actual = sha256_file(exe) if fingerprint is None else fingerprint
    evidence["executable"].update(actual.evidence())
    if failure := executable_hash_failure(actual.sha256, expected_hash):
        raise HarnessFailure(failure)
    try:
        pe = inspect_pe(exe)
    except (OSError, ValueError):
        raise HarnessFailure("EXECUTABLE_NOT_X64_PE") from None
    evidence["executable"].update(pe)
    evidence["executable"]["hash_verified"] = True

    win32, parent, environment = environment_preflight()
    evidence["environment"] = environment
    return win32, parent


class NativeSession:
    """What one `mt.py accept` invocation shares across the goals it runs.

    Its `preflight` hashes the executable and samples the environment once,
    asks Windows to keep the display and system on, and saves the user's text
    clipboard once (an empty or text-only clipboard is a precondition); per
    editor read the harness then only copies and reads. `close`
    restores the clipboard and releases the display once, after every app has
    exited. A harness killed mid-run cannot restore the clipboard.

    A `shared` session (`accept all`) also copies the executable once for
    every goal; otherwise the copy lives in the goal's own workdir.
    """

    def __init__(self, *, shared: bool = False) -> None:
        self.shared = shared
        self._binding: tuple[Path, str] | None = None
        self._preflight_evidence: dict[str, Any] = {}
        self._preflight_result: tuple[Win32, SecurityContext] | None = None
        self._preflight_error: BaseException | None = None
        self._awake: Win32 | None = None
        self._clipboard_saved = False
        self._clipboard: str | None = None
        self._root: Path | None = None
        self._copy: tuple[Path, Fingerprint] | None = None

    def preflight(
        self, exe: Path, expected_hash: str, evidence: dict[str, Any]
    ) -> tuple[Win32, SecurityContext]:
        if self._binding is None:
            self._binding = (exe, expected_hash)
            scratch: dict[str, Any] = {"executable": {}, "environment": {}}
            try:
                win32, parent = _preflight(exe, expected_hash, scratch)
                win32.keep_display_awake()
                self._awake = win32
                snapshot = read_clipboard_text_settled(
                    read_clipboard_text, sequence=clipboard_sequence_number
                )
                if snapshot is CLIPBOARD_SNAPSHOT_UNKNOWN:
                    raise HarnessBlocked("CLIPBOARD_SNAPSHOT_UNKNOWN")
                self._clipboard = snapshot
                self._clipboard_saved = True
                self._preflight_result = (win32, parent)
            except Exception as error:
                self._preflight_error = error
            self._preflight_evidence = scratch
        elif self._binding != (exe, expected_hash):
            raise RuntimeError("a native session binds one executable")
        evidence["executable"].update(self._preflight_evidence["executable"])
        evidence["environment"] = copy.deepcopy(self._preflight_evidence["environment"])
        if self._preflight_error is not None:
            raise self._preflight_error
        assert self._preflight_result is not None
        return self._preflight_result

    def copy_executable(self, exe: Path, workdir: Path) -> tuple[Path, Fingerprint]:
        """The isolated executable copy the apps launch from, and its hash."""
        if self._copy is not None:
            return self._copy
        if self.shared:
            if self._root is None:
                self._root = Path(tempfile.mkdtemp(prefix="markturbo-native-session-")).resolve()
            directory = self._root
        else:
            directory = workdir / "bin"
            directory.mkdir()
        copied = Path(shutil.copy2(exe, directory / exe.name)).resolve()
        result = (copied, sha256_file(copied))
        if self.shared:
            self._copy = result
        return result

    def close(self) -> str | None:
        """Undo what the session changed; the first failure's code, if any."""
        failure: str | None = None
        if self._clipboard_saved:
            self._clipboard_saved = False
            try:
                write_clipboard_text_verified(
                    self._clipboard,
                    write_clipboard_text,
                    read_clipboard_text,
                    clipboard_sequence_number,
                )
            except Exception:
                failure = "CLIPBOARD_RESTORE_FAILED"
            self._clipboard = None
        if self._awake is not None:
            self._awake.allow_display_sleep()
            self._awake = None
        if self._root is not None:
            try:
                remove_tree_with_retry(self._root)
            except OSError:
                failure = failure or "SESSION_CLEANUP_FAILED"
            self._root = None
        return failure


_ACTIVE_SESSION: contextvars.ContextVar[NativeSession | None] = contextvars.ContextVar(
    "markturbo_native_session", default=None
)


def _completion_status(returncode: int) -> str:
    return {0: "PASS", 1: "FAIL", 2: "BLOCKED"}[returncode]


def _complete_early(
    evidence: dict[str, Any],
    required_case_ids: tuple[str, ...],
    returncode: int,
    code: str,
    *,
    blocked: bool,
    finalize_evidence: Callable[[dict[str, Any]], None] | None = None,
) -> tuple[int, dict[str, Any], str]:
    mark_remaining_cases(
        evidence,
        0,
        "BLOCKED" if blocked else "NOT_RUN",
        code,
    )
    if finalize_evidence is not None:
        finalize_evidence(evidence)
    complete_evidence(evidence, _completion_status(returncode), required_case_ids)
    return returncode, evidence, code


def _record_cleanup_failure(
    evidence: dict[str, Any],
    required_case_ids: tuple[str, ...],
    current_index: int,
    code: str,
    failure_type: str,
) -> None:
    failed = evidence["cases"][min(current_index, len(required_case_ids) - 1)]
    failed.update(
        status="FAIL",
        reason_code=code,
        failure_type=failure_type,
        duration_ms=failed["duration_ms"] or 0.0,
    )
    for case in evidence["cases"][current_index + 1 :]:
        if case["status"] != "PASS":
            case.update(
                status="NOT_RUN",
                reason_code="SKIPPED_AFTER_CLEANUP_FAILURE",
                failure_type=None,
                duration_ms=None,
            )


def worst_returncode(*returncodes: int) -> int:
    """The decisive exit status: FAIL (1) over BLOCKED (2) over PASS (0).

    A FAIL is a behavioural verdict; BLOCKED only says the environment kept a
    run from reaching one.
    """
    return max(returncodes, key=lambda code: {0: 0, 2: 1, 1: 2}[code])


def run_native_acceptance(
    args: argparse.Namespace, plan: NativeRunPlan, session: NativeSession | None = None
) -> tuple[int, dict[str, Any], str]:
    """Run one goal's native cases with one fail-closed lifecycle.

    `session` is the invocation's shared `NativeSession` (`accept all`);
    without one the run owns a session and closes it before returning.
    """
    owned = session is None
    active = NativeSession() if session is None else session
    metrics = RunMetrics()
    token = _ACTIVE_SESSION.set(active)
    metrics_token = _ACTIVE_METRICS.set(metrics)
    try:
        returncode, evidence, code = _run_goal(args, plan, active)
        evidence["metrics"] = metrics.evidence()
    finally:
        _ACTIVE_METRICS.reset(metrics_token)
        _ACTIVE_SESSION.reset(token)
        close_failure = active.close() if owned else None
    if close_failure is not None:
        returncode, code = 1, close_failure
        args.cleanup_failed = True
        started = [index for index, case in enumerate(evidence["cases"]) if case["status"] != "NOT_RUN"]
        _record_cleanup_failure(
            evidence,
            plan.required_case_ids,
            started[-1] if started else 0,
            code,
            "HarnessFailure",
        )
        if plan.finalize_evidence is not None:
            plan.finalize_evidence(evidence)
        complete_evidence(evidence, "FAIL", plan.required_case_ids)
    return returncode, evidence, code


def _run_goal(
    args: argparse.Namespace, plan: NativeRunPlan, session: NativeSession
) -> tuple[int, dict[str, Any], str]:
    evidence = plan.new_evidence(args.expect_exe_sha256)
    args.debug_workdir = None
    # Set when the goal's processes or workdir may outlive it, so a suite
    # stops rather than run the next goal beside them.
    args.cleanup_failed = False

    # A missing executable is the first, unambiguous acceptance failure.
    if not args.exe.is_file():
        return _complete_early(
            evidence,
            plan.required_case_ids,
            1,
            "EXECUTABLE_MISSING",
            blocked=False,
            finalize_evidence=plan.finalize_evidence,
        )

    try:
        exe = args.exe.resolve(strict=False)
        win32, parent_context = plan.preflight(exe, args.expect_exe_sha256, evidence)
        ui_types = plan.ui_types_loader()
    except HarnessBlocked as error:
        return _complete_early(
            evidence,
            plan.required_case_ids,
            2,
            error.code,
            blocked=True,
            finalize_evidence=plan.finalize_evidence,
        )
    except HarnessFailure as error:
        return _complete_early(
            evidence,
            plan.required_case_ids,
            1,
            error.code,
            blocked=False,
            finalize_evidence=plan.finalize_evidence,
        )
    except Exception as error:
        return _complete_early(
            evidence,
            plan.required_case_ids,
            1,
            f"PREFLIGHT_{safe_exception_name(error).upper()}",
            blocked=False,
            finalize_evidence=plan.finalize_evidence,
        )

    try:
        root = Path(tempfile.mkdtemp(prefix=plan.workdir_prefix)).resolve()
    except OSError as error:
        return _complete_early(
            evidence,
            plan.required_case_ids,
            1,
            f"ISOLATION_{safe_exception_name(error).upper()}",
            blocked=False,
            finalize_evidence=plan.finalize_evidence,
        )

    selected_index = (
        plan.required_case_ids.index(args.case) if getattr(args, "case", None) else 0
    )
    keep_going = bool(getattr(args, "keep_going", False))
    current_index = selected_index
    harness: NativeHarness | None = None
    returncode, code = 1, "INTERNAL_NO_RESULT"
    try:
        try:
            copied_exe, copied = session.copy_executable(exe, root)
            evidence["executable"]["copied_sha256"] = copied.sha256
            evidence["executable"]["copy_hash_verified"] = (
                copied.sha256 == args.expect_exe_sha256
            )
            if not evidence["executable"]["copy_hash_verified"]:
                raise HarnessFailure("COPIED_EXECUTABLE_HASH_MISMATCH")
            harness = plan.harness_factory(
                copied_exe,
                root,
                args.ui_timeout,
                win32,
                *ui_types,
                parent_context,
            )
            scenarios = plan.scenarios(harness)
            if len(scenarios) != len(plan.required_case_ids):
                raise RuntimeError("scenario count does not match required cases")
        except HarnessBlocked as error:
            mark_remaining_cases(evidence, current_index, "BLOCKED", error.code)
            returncode, code = 2, error.code
        except HarnessFailure as error:
            mark_remaining_cases(evidence, current_index, "NOT_RUN", error.code)
            returncode, code = 1, error.code
        except OSError:
            code = "ISOLATION_COPY_FAILED"
            mark_remaining_cases(evidence, current_index, "NOT_RUN", code)
            returncode = 1
        except Exception as error:
            code = f"ISOLATION_{safe_exception_name(error).upper()}"
            mark_remaining_cases(evidence, current_index, "NOT_RUN", code)
            returncode = 1
        else:
            selected = (
                ((selected_index, scenarios[selected_index]),)
                if getattr(args, "case", None)
                else tuple(enumerate(scenarios))
            )
            # With `keep_going` a FAIL does not stop the later cases; the
            # first FAIL still decides the run. BLOCKED always stops.
            first_failure: str | None = None
            for current_index, scenario in selected:
                case = evidence["cases"][current_index]
                started = time.perf_counter()
                try:
                    case["observations"] = scenario()
                except HarnessBlocked as error:
                    case["observations"].update(error.diagnostics)
                    case.update(
                        status="BLOCKED",
                        reason_code=error.code,
                        duration_ms=round((time.perf_counter() - started) * 1000, 3),
                    )
                    mark_remaining_cases(
                        evidence, current_index + 1, "BLOCKED", "SKIPPED_AFTER_BLOCKED"
                    )
                    returncode, code = (1, first_failure) if first_failure else (2, error.code)
                    break
                except Exception as error:
                    failure_code = (
                        error.code if isinstance(error, HarnessFailure) else "INTERNAL_FAILURE"
                    )
                    if isinstance(error, HarnessFailure):
                        # Content-free failure diagnostics; the goal's contract
                        # validates them on evidence write.
                        case["observations"].update(error.observations)
                    case.update(
                        status="FAIL",
                        reason_code=failure_code,
                        failure_type=(
                            safe_failure_type(error)
                            if isinstance(error, HarnessFailure)
                            else safe_exception_name(error)
                        ),
                        duration_ms=round((time.perf_counter() - started) * 1000, 3),
                    )
                    first_failure = first_failure or failure_code
                    if keep_going:
                        continue
                    mark_remaining_cases(
                        evidence, current_index + 1, "NOT_RUN", "SKIPPED_AFTER_FAILURE"
                    )
                    returncode, code = 1, failure_code
                    break
                case.update(status="PASS", duration_ms=round((time.perf_counter() - started) * 1000, 3))
            else:
                if first_failure is not None:
                    returncode, code = 1, first_failure
                elif getattr(args, "case", None):
                    returncode, code = 1, "PARTIAL_CASE_RUN"
                else:
                    returncode, code = 0, "ALL_REQUIRED_CASES"
    finally:
        cleanup_succeeded = False
        try:
            if harness is not None:
                harness.cleanup()
            cleanup_succeeded = True
        except HarnessFailure as error:
            returncode, code = 1, error.code
            _record_cleanup_failure(
                evidence,
                plan.required_case_ids,
                current_index,
                error.code,
                safe_failure_type(error),
            )
        except Exception as error:
            returncode, code = 1, "CLEANUP_INTERNAL_FAILURE"
            _record_cleanup_failure(
                evidence,
                plan.required_case_ids,
                current_index,
                code,
                safe_exception_name(error),
            )

        args.cleanup_failed = not cleanup_succeeded
        if not cleanup_succeeded or (
            returncode != 0 and getattr(args, "keep_workdir_on_failure", False)
        ):
            args.debug_workdir = root
        else:
            try:
                remove_tree_with_retry(root)
            except OSError as error:
                returncode, code = 1, "ISOLATION_CLEANUP_FAILED"
                args.cleanup_failed = True
                _record_cleanup_failure(
                    evidence,
                    plan.required_case_ids,
                    current_index,
                    code,
                    safe_exception_name(error),
                )
                if root.exists():
                    args.debug_workdir = root

    if plan.finalize_evidence is not None:
        plan.finalize_evidence(evidence)
    complete_evidence(evidence, _completion_status(returncode), plan.required_case_ids)
    return returncode, evidence, code


def _persist_and_report(
    args: argparse.Namespace,
    plan: NativeRunPlan,
    returncode: int,
    evidence: dict[str, Any],
    code: str,
) -> int:
    try:
        write_evidence(args.evidence, evidence, plan.validate_evidence)
    except (OSError, ValueError):
        print("FAIL: EVIDENCE_WRITE_FAILED", file=sys.stderr)
        return 1
    status = _completion_status(returncode)
    stream = sys.stdout if returncode == 0 else sys.stderr
    print(f"{status}: {code}", file=stream)
    print(f"evidence: {args.evidence.resolve()}", file=stream)
    if getattr(args, "debug_workdir", None) is not None:
        print(f"debug workdir: {args.debug_workdir}", file=stream)
    return returncode


def main_native_acceptance(
    args: argparse.Namespace, plan: NativeRunPlan, session: NativeSession | None = None
) -> int:
    """Run, atomically persist, and report a native acceptance result."""
    returncode, evidence, code = run_native_acceptance(args, plan, session)
    return _persist_and_report(args, plan, returncode, evidence, code)


def main_native_acceptance_suite(
    runs: list[tuple[str, argparse.Namespace, NativeRunPlan]], *, keep_going: bool
) -> int:
    """Run several goals in one process and one shared `NativeSession`.

    The executable is hashed, the environment sampled, the clipboard saved and
    the executable copied once; each goal keeps its own workdir and writes its
    own evidence. `keep_going` applies to every goal's cases and across goals:
    a goal BLOCKED stops the later goals, and so does a goal FAIL unless
    `keep_going`; a goal whose cleanup failed (`args.cleanup_failed`) stops
    them regardless; a stopped goal still writes its evidence (every
    case BLOCKED or NOT_RUN with a SKIPPED_AFTER_* reason). The exit status is
    the worst goal status (`worst_returncode`); a session that cannot restore
    the clipboard fails the command without changing any goal's evidence.
    """
    session = NativeSession(shared=True)
    overall = 0
    stopped: tuple[int, str] | None = None
    try:
        for name, args, plan in runs:
            print(f"== {name}", flush=True)
            args.keep_going = keep_going
            if stopped is None:
                returncode = main_native_acceptance(args, plan, session)
                if getattr(args, "cleanup_failed", False):
                    stopped = (1, "SKIPPED_AFTER_CLEANUP_FAILURE")
                elif returncode == 2:
                    stopped = (2, "SKIPPED_AFTER_BLOCKED")
                elif returncode == 1 and not keep_going:
                    stopped = (1, "SKIPPED_AFTER_FAILURE")
            else:
                args.debug_workdir = None
                skipped, evidence, code = _complete_early(
                    plan.new_evidence(args.expect_exe_sha256),
                    plan.required_case_ids,
                    stopped[0],
                    stopped[1],
                    blocked=stopped[0] == 2,
                    finalize_evidence=plan.finalize_evidence,
                )
                returncode = _persist_and_report(args, plan, skipped, evidence, code)
            overall = worst_returncode(overall, returncode)
    finally:
        close_failure = session.close()
    if close_failure is not None:
        print(f"FAIL: {close_failure}", file=sys.stderr)
        overall = worst_returncode(overall, 1)
    print(f"overall: {_completion_status(overall)}", file=sys.stdout if overall == 0 else sys.stderr)
    return overall
