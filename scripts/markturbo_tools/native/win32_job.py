"""Suspended launches and Job Object ownership for native acceptance."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import math
import os
import shutil
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .runtime import HarnessFailure, safe_exception_name


JOB_OBJECT_BASIC_PROCESS_ID_LIST = 3
ERROR_MORE_DATA = 234


WINDOWS_LAUNCH_ERROR_CODES = {
    2: "PROCESS_LAUNCH_FILE_NOT_FOUND",
    3: "PROCESS_LAUNCH_PATH_NOT_FOUND",
    5: "PROCESS_LAUNCH_ACCESS_DENIED",
    193: "PROCESS_LAUNCH_BAD_EXE_FORMAT",
    740: "PROCESS_LAUNCH_ELEVATION_REQUIRED",
}
ISOLATION_CLEANUP_TIMEOUT = 5.0
ISOLATION_CLEANUP_RETRY_INTERVAL = 0.05
PROCESS_CLEANUP_TIMEOUT = 5.0
CREATE_SUSPENDED = 0x00000004
JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x00002000
JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO = 4
JOB_OBJECT_COMPLETION_KEY = 1
WAIT_TIMEOUT = 258


class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("PerProcessUserTimeLimit", ctypes.c_int64),
        ("PerJobUserTimeLimit", ctypes.c_int64),
        ("LimitFlags", wt.DWORD),
        ("MinimumWorkingSetSize", ctypes.c_size_t),
        ("MaximumWorkingSetSize", ctypes.c_size_t),
        ("ActiveProcessLimit", wt.DWORD),
        ("Affinity", ctypes.c_size_t),
        ("PriorityClass", wt.DWORD),
        ("SchedulingClass", wt.DWORD),
    ]


class IO_COUNTERS(ctypes.Structure):
    _fields_ = [(name, ctypes.c_uint64) for name in (
        "ReadOperationCount", "WriteOperationCount", "OtherOperationCount",
        "ReadTransferCount", "WriteTransferCount", "OtherTransferCount",
    )]


class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
    _fields_ = [
        ("BasicLimitInformation", JOBOBJECT_BASIC_LIMIT_INFORMATION),
        ("IoInfo", IO_COUNTERS),
        ("ProcessMemoryLimit", ctypes.c_size_t),
        ("JobMemoryLimit", ctypes.c_size_t),
        ("PeakProcessMemoryUsed", ctypes.c_size_t),
        ("PeakJobMemoryUsed", ctypes.c_size_t),
    ]


class JOBOBJECT_ASSOCIATE_COMPLETION_PORT(ctypes.Structure):
    _fields_ = [("CompletionKey", wt.LPVOID), ("CompletionPort", wt.HANDLE)]


class JOBOBJECT_BASIC_PROCESS_ID_LIST(ctypes.Structure):
    _fields_ = [
        ("NumberOfAssignedProcesses", wt.DWORD),
        ("NumberOfProcessIdsInList", wt.DWORD),
        ("ProcessIdList", ctypes.c_size_t * 1),
    ]


@dataclass(frozen=True)
class LaunchSpec:
    args: tuple[str, ...]
    cwd: str
    env: dict[str, str]
    stderr_path: Path


def launch_failure_code(error: OSError) -> str:
    """Map Win32 launch errors without exposing exception text or paths."""
    for value in (getattr(error, "winerror", None), error.errno):
        if isinstance(value, int):
            if code := WINDOWS_LAUNCH_ERROR_CODES.get(value & 0xFFFF):
                return code
    return "PROCESS_LAUNCH_FAILED"


def build_launch_spec(
    copied_exe: Path,
    target: Path | None,
    data_root: Path,
    config_root: Path,
    workspace_root: Path,
    stderr_path: Path,
    base_env: dict[str, str] | None = None,
    ephemeral_openai_api_key: str | None = None,
) -> LaunchSpec:
    paths = [copied_exe, data_root, config_root, workspace_root, stderr_path]
    if target is not None:
        paths.append(target)
    if any(not path.is_absolute() for path in paths):
        raise ValueError("launch paths must be absolute")
    env = dict(os.environ if base_env is None else base_env)
    for secret in ("ANTHROPIC_API_KEY", "OPENAI_API_KEY", "MARKTURBO_TRANSLATE_MODEL"):
        env.pop(secret, None)
    env.update(
        {
            "MARKTURBO_DATA_DIR": str(data_root),
            "MARKTURBO_CONFIG_DIR": str(config_root),
            "RUST_LOG": "debug",
        }
    )
    if ephemeral_openai_api_key is not None:
        if not ephemeral_openai_api_key:
            raise ValueError("ephemeral OpenAI API key must not be empty")
        env["OPENAI_API_KEY"] = ephemeral_openai_api_key
    return LaunchSpec(
        args=(str(copied_exe),) if target is None else (str(copied_exe), str(target)),
        cwd=str(workspace_root),
        env=env,
        stderr_path=stderr_path,
    )


class ProcessApi:
    kernel32: Any

    def _declare_job_api(self) -> None:
        self.kernel32.CreateJobObjectW.argtypes = [wt.LPVOID, wt.LPCWSTR]
        self.kernel32.CreateJobObjectW.restype = wt.HANDLE
        self.kernel32.SetInformationJobObject.argtypes = [wt.HANDLE, ctypes.c_int, wt.LPVOID, wt.DWORD]
        self.kernel32.SetInformationJobObject.restype = wt.BOOL
        self.kernel32.QueryInformationJobObject.argtypes = [
            wt.HANDLE,
            ctypes.c_int,
            wt.LPVOID,
            wt.DWORD,
            ctypes.POINTER(wt.DWORD),
        ]
        self.kernel32.QueryInformationJobObject.restype = wt.BOOL
        self.kernel32.AssignProcessToJobObject.argtypes = [wt.HANDLE, wt.HANDLE]
        self.kernel32.AssignProcessToJobObject.restype = wt.BOOL
        self.kernel32.TerminateJobObject.argtypes = [wt.HANDLE, wt.UINT]
        self.kernel32.TerminateJobObject.restype = wt.BOOL
        self.kernel32.CreateIoCompletionPort.argtypes = [wt.HANDLE, wt.HANDLE, ctypes.c_size_t, wt.DWORD]
        self.kernel32.CreateIoCompletionPort.restype = wt.HANDLE
        self.kernel32.GetQueuedCompletionStatus.argtypes = [
            wt.HANDLE, ctypes.POINTER(wt.DWORD), ctypes.POINTER(ctypes.c_size_t),
            ctypes.POINTER(wt.LPVOID), wt.DWORD,
        ]
        self.kernel32.GetQueuedCompletionStatus.restype = wt.BOOL
        self.kernel32.ResumeThread.argtypes = [wt.HANDLE]
        self.kernel32.ResumeThread.restype = wt.DWORD
        self.kernel32.WaitForSingleObject.argtypes = [wt.HANDLE, wt.DWORD]
        self.kernel32.WaitForSingleObject.restype = wt.DWORD
        self.kernel32.GetExitCodeProcess.argtypes = [wt.HANDLE, ctypes.POINTER(wt.DWORD)]
        self.kernel32.GetExitCodeProcess.restype = wt.BOOL

    def create_suspended_process(self, spec: LaunchSpec) -> tuple[int, int, int]:
        # CPython's Windows primitive retains the primary thread handle (Popen
        # closes it). Its STARTUPINFO handle_list avoids leaking other handles.
        import _winapi
        import msvcrt

        handles: list[int] = []
        try:
            with open(os.devnull, "r+b") as null, spec.stderr_path.open("ab") as stderr:
                current = _winapi.GetCurrentProcess()
                for stream in (null, stderr):
                    handles.append(_winapi.DuplicateHandle(
                        current, msvcrt.get_osfhandle(stream.fileno()), current,
                        0, True, _winapi.DUPLICATE_SAME_ACCESS,
                    ))
                startup = subprocess.STARTUPINFO()
                startup.dwFlags = subprocess.STARTF_USESTDHANDLES
                startup.hStdInput = startup.hStdOutput = handles[0]
                startup.hStdError = handles[1]
                startup.lpAttributeList = {"handle_list": handles}
                process, thread, pid, _tid = _winapi.CreateProcess(
                    spec.args[0], subprocess.list2cmdline(spec.args), None, None,
                    True, CREATE_SUSPENDED, spec.env, spec.cwd, startup,
                )
                return process, thread, pid
        finally:
            for handle in handles:
                _winapi.CloseHandle(handle)


class OwnedProcess:
    """One suspended launch and its non-breakaway descendants, never a PID tree scan."""

    def __init__(self, win32: ProcessApi, spec: LaunchSpec) -> None:
        self.win32 = win32
        self.spec = spec
        self.pid = 0
        self.returncode: int | None = None
        self._job = self._port = self._process = self._thread = None
        self._assigned = False
        self._closed = False
        self._cleanup_failure: HarnessFailure | None = None

    def start(self) -> None:
        kernel = self.win32.kernel32
        try:
            self._job = kernel.CreateJobObjectW(None, None)
            if not self._job:
                raise HarnessFailure("PROCESS_JOB_CREATE_FAILED")
            limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION()
            # Neither BREAKAWAY_OK nor SILENT_BREAKAWAY_OK is enabled.
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            if not kernel.SetInformationJobObject(
                self._job, 9, ctypes.byref(limits), ctypes.sizeof(limits)
            ):
                raise HarnessFailure("PROCESS_JOB_LIMIT_FAILED")
            self._port = kernel.CreateIoCompletionPort(wt.HANDLE(-1), None, 0, 1)
            if not self._port:
                raise HarnessFailure("PROCESS_JOB_PORT_CREATE_FAILED")
            association = JOBOBJECT_ASSOCIATE_COMPLETION_PORT(
                JOB_OBJECT_COMPLETION_KEY, self._port
            )
            if not kernel.SetInformationJobObject(
                self._job, 7, ctypes.byref(association), ctypes.sizeof(association)
            ):
                raise HarnessFailure("PROCESS_JOB_PORT_ASSOCIATE_FAILED")
            self._process, self._thread, self.pid = self.win32.create_suspended_process(
                self.spec
            )
            if not kernel.AssignProcessToJobObject(self._job, self._process):
                raise HarnessFailure("PROCESS_JOB_ASSIGN_FAILED")
            self._assigned = True
            if kernel.ResumeThread(self._thread) == 0xFFFFFFFF:
                raise HarnessFailure("PROCESS_RESUME_FAILED")
            if not kernel.CloseHandle(self._thread):
                raise HarnessFailure("PROCESS_HANDLE_CLOSE_FAILED")
            self._thread = None
        except BaseException:
            self.cleanup()
            raise

    def active_process_ids(self) -> tuple[int, ...]:
        if self._closed or not self._job:
            raise HarnessFailure("PROCESS_JOB_UNAVAILABLE")
        capacity = 16
        while True:
            buffer_size = (
                ctypes.sizeof(wt.DWORD) * 2 + ctypes.sizeof(ctypes.c_size_t) * capacity
            )
            buffer = ctypes.create_string_buffer(buffer_size)
            returned = wt.DWORD()
            succeeded = self.win32.kernel32.QueryInformationJobObject(
                self._job,
                JOB_OBJECT_BASIC_PROCESS_ID_LIST,
                buffer,
                buffer_size,
                ctypes.byref(returned),
            )
            info = ctypes.cast(
                buffer, ctypes.POINTER(JOBOBJECT_BASIC_PROCESS_ID_LIST)
            ).contents
            assigned = int(info.NumberOfAssignedProcesses)
            count = int(info.NumberOfProcessIdsInList)
            if succeeded:
                if assigned > capacity or count > capacity:
                    capacity = max(capacity * 2, assigned, count)
                    continue
                if count == 0:
                    raise HarnessFailure("PROCESS_JOB_EMPTY")
                process_ids = (ctypes.c_size_t * count).from_buffer(
                    buffer, ctypes.sizeof(wt.DWORD) * 2
                )
                return tuple(int(process_ids[index]) for index in range(count))
            if ctypes.get_last_error() != ERROR_MORE_DATA:
                raise HarnessFailure("PROCESS_JOB_QUERY_FAILED")
            capacity = max(capacity * 2, assigned, count)

    def poll(self) -> int | None:
        try:
            return self.wait(0)
        except subprocess.TimeoutExpired:
            return None

    def wait(self, timeout: float) -> int:
        if self.returncode is None:
            if self._cleanup_failure is not None:
                raise self._cleanup_failure
            result = self.win32.kernel32.WaitForSingleObject(
                self._process, math.ceil(timeout * 1000)
            )
            if result == WAIT_TIMEOUT:
                raise subprocess.TimeoutExpired(self.spec.args, timeout)
            if result != 0:
                raise HarnessFailure("PROCESS_WAIT_FAILED")
            code = wt.DWORD()
            if not self.win32.kernel32.GetExitCodeProcess(self._process, ctypes.byref(code)):
                raise HarnessFailure("PROCESS_EXIT_CODE_FAILED")
            self.returncode = int(code.value)
        return self.returncode

    def _wait_for_empty_job(self) -> None:
        # A job handle is NOT signaled on ordinary last-process exit. Subscribe
        # before assignment, then consume the private port's active-zero message.
        # Job notifications are not guaranteed delivery: absence is a failure,
        # never permission to scan/remove artifacts or infer quiescence from a PID.
        deadline = time.monotonic() + PROCESS_CLEANUP_TIMEOUT
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise HarnessFailure("PROCESS_JOB_QUIESCENCE_TIMEOUT")
            message = wt.DWORD()
            key = ctypes.c_size_t()
            overlapped = wt.LPVOID()
            if not self.win32.kernel32.GetQueuedCompletionStatus(
                self._port, ctypes.byref(message), ctypes.byref(key),
                ctypes.byref(overlapped), math.ceil(remaining * 1000),
            ):
                code = (
                    "PROCESS_JOB_QUIESCENCE_TIMEOUT"
                    if ctypes.get_last_error() == WAIT_TIMEOUT
                    else "PROCESS_JOB_QUIESCENCE_WAIT_FAILED"
                )
                raise HarnessFailure(code)
            if (
                key.value == JOB_OBJECT_COMPLETION_KEY
                and message.value == JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO
            ):
                return

    def cleanup(self) -> None:
        if not self._closed:
            kernel = self.win32.kernel32
            try:
                if self._assigned:
                    # Stop only this launch's job, even if its parent already exited.
                    if not kernel.TerminateJobObject(self._job, 1):
                        raise HarnessFailure("PROCESS_JOB_TERMINATE_FAILED")
                    self._wait_for_empty_job()
                elif self._process:
                    # Assignment failed: the unowned primary thread is still suspended.
                    if not kernel.TerminateProcess(self._process, 1):
                        raise HarnessFailure("CLEANUP_REAP_FAILED")
                if self._process:
                    self.wait(PROCESS_CLEANUP_TIMEOUT)
            except HarnessFailure as error:
                self._cleanup_failure = error
            except (OSError, subprocess.TimeoutExpired) as error:
                self._cleanup_failure = HarnessFailure(
                    "CLEANUP_REAP_FAILED", safe_exception_name(error)
                )
            except BaseException as error:
                self._cleanup_failure = HarnessFailure(
                    "CLEANUP_REAP_FAILED", safe_exception_name(error)
                )
                raise
            finally:
                # Closing the job is a kill-on-close backstop, not proof of exit.
                for name in ("_job", "_thread", "_process", "_port"):
                    handle = getattr(self, name)
                    if handle and not kernel.CloseHandle(handle):
                        self._cleanup_failure = self._cleanup_failure or HarnessFailure(
                            "PROCESS_HANDLE_CLOSE_FAILED"
                        )
                    setattr(self, name, None)
                self._closed = True
        if self._cleanup_failure is not None:
            raise self._cleanup_failure


def remove_tree_with_retry(root: Path, timeout: float = ISOLATION_CLEANUP_TIMEOUT) -> None:
    deadline = time.perf_counter() + timeout
    while True:
        try:
            shutil.rmtree(root)
            return
        except FileNotFoundError:
            return
        except PermissionError:
            if time.perf_counter() >= deadline:
                raise
            time.sleep(ISOLATION_CLEANUP_RETRY_INTERVAL)
