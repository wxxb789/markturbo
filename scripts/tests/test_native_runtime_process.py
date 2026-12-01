"""The shared native runtime's platform, process and artifact boundaries, against fakes."""

from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import hashlib
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from unittest import mock

from scripts.markturbo_tools.native import app as native_app, app as native_app, runtime, win32 as native_win32, win32 as native_win32

from ._native_support import HASH, minimal_pe


class OwnedKernel:
    """Kernel boundary fake: termination requests do not themselves prove exit."""

    JOB, PORT, PROCESS, THREAD = 101, 102, 103, 104

    def __init__(self, fail: str = "") -> None:
        self.fail = fail
        self.events: list[str] = []
        self.opened: set[int] = set()
        self.closed: list[int] = []
        self.parent_exited = False
        self.parent_code = 0
        self.descendant_alive = False
        self.completions = iter((6, 7, native_win32.JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO))
        self.completion_timeouts: list[int] = []

    def _open(self, stage: str, handle: int) -> int:
        self.events.append(stage)
        if self.fail == stage:
            return 0
        self.opened.add(handle)
        return handle

    def CreateJobObjectW(self, *_args):
        return self._open("job", self.JOB)

    def SetInformationJobObject(self, job, kind, value, size):
        assert job == self.JOB
        stage = "limits" if kind == 9 else "associate"
        self.events.append(stage)
        if kind == 9:
            self.limit_flags = value._obj.BasicLimitInformation.LimitFlags
        else:
            assert kind == 7
            assert value._obj.CompletionPort == self.PORT
            assert value._obj.CompletionKey == native_win32.JOB_OBJECT_COMPLETION_KEY
        return self.fail != stage

    def CreateIoCompletionPort(self, *_args):
        return self._open("port", self.PORT)

    def create_suspended_process(self, spec):
        self.events.append("create-suspended")
        if self.fail == "create-suspended":
            raise OSError(5, "synthetic launch failure")
        self.opened.update((self.PROCESS, self.THREAD))
        return self.PROCESS, self.THREAD, 73

    def AssignProcessToJobObject(self, job, process):
        assert (job, process) == (self.JOB, self.PROCESS)
        self.events.append("assign")
        return self.fail != "assign"

    def ResumeThread(self, thread):
        assert thread == self.THREAD
        self.events.append("resume")
        if self.fail == "resume":
            return 0xFFFFFFFF
        self.descendant_alive = True
        return 1

    def post_close(self, hwnd):
        self.events.append("close-window")
        if self.fail != "parent-close":
            self.parent_exited = True

    def WaitForSingleObject(self, handle, timeout):
        assert handle == self.PROCESS, "A job handle is not an exit notification"
        return 0 if self.parent_exited else native_win32.WAIT_TIMEOUT

    def GetExitCodeProcess(self, process, code):
        assert process == self.PROCESS
        code._obj.value = self.parent_code
        return True

    def TerminateProcess(self, process, code):
        assert process == self.PROCESS
        self.events.append("terminate-parent")
        self.parent_exited = True
        self.parent_code = code
        return True

    def TerminateJobObject(self, job, code):
        assert job == self.JOB
        self.events.append("terminate-job")
        return self.fail != "terminate-job"

    def GetQueuedCompletionStatus(self, port, message, key, overlapped, timeout):
        assert port == self.PORT
        self.completion_timeouts.append(timeout)
        if self.fail == "completion":
            self.events.append("completion-timeout")
            return False
        message._obj.value = next(self.completions)
        key._obj.value = native_win32.JOB_OBJECT_COMPLETION_KEY
        self.events.append(f"completion-{message._obj.value}")
        if message._obj.value == native_win32.JOB_OBJECT_MSG_ACTIVE_PROCESS_ZERO:
            if not self.parent_exited:
                self.parent_code = 1
            self.parent_exited = True
            self.descendant_alive = False
        return True

    def CloseHandle(self, handle):
        assert handle in self.opened and handle not in self.closed
        self.closed.append(handle)
        if handle == self.JOB:
            self.descendant_alive = False  # Kill-on-close is only a backstop.
        return True


def owned_harness(root, harness_type=native_app.NativeHarness, kernel=None):
    kernel = kernel or OwnedKernel()
    win32 = object.__new__(native_win32.Win32)
    win32.kernel32 = kernel
    win32.create_suspended_process = kernel.create_suspended_process
    win32.post_close = kernel.post_close
    win32.security_context = lambda _pid: runtime.SecurityContext(7, 0x2000, "medium")
    win32.require_foreground = mock.Mock()
    application = mock.Mock()
    application.connect.return_value = application
    application.top_window.return_value.handle = 73
    harness = harness_type(
        root / "app.exe", root, 1.0, win32, mock.Mock(return_value=application),
        None, None, None, None, runtime.SecurityContext(7, 0x2000, "medium"),
    )
    return harness, kernel


def launch_owned(harness):
    return harness.launch_app(None, *harness.case_roots("owned"))


class ArtifactContainsTests(unittest.TestCase):
    def test_finds_a_pattern_split_across_the_read_chunk_boundary(self) -> None:
        pattern = b"cross-boundary"
        payload = b"x" * (1024 * 1024 - 5) + pattern
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "artifact.bin"
            path.write_bytes(payload)

            self.assertEqual(runtime.artifact_contains(path, (pattern,)), pattern)

    def test_pattern_tuple_order_wins_over_file_position(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "artifact.bin"
            path.write_bytes(b"second pattern appears before first")

            self.assertEqual(
                runtime.artifact_contains(path, (b"first", b"second")), b"first"
            )


def replace_file(destination: Path, replacement: Path, backup: Path) -> None:
    """The app's atomic save: mt-core `commit.rs` `replace_file`."""
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.ReplaceFileW.argtypes = [
        wt.LPCWSTR, wt.LPCWSTR, wt.LPCWSTR, wt.DWORD, wt.LPVOID, wt.LPVOID,
    ]
    kernel32.ReplaceFileW.restype = wt.BOOL
    replace_file_write_through = 0x00000001
    if not kernel32.ReplaceFileW(
        str(destination), str(replacement), str(backup), replace_file_write_through, None, None
    ):
        raise ctypes.WinError(ctypes.get_last_error())


@unittest.skipUnless(sys.platform == "win32", "the app's save uses ReplaceFileW")
class SharedFileReadTests(unittest.TestCase):
    def test_the_apps_replace_succeeds_while_the_harness_hashes_the_file(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "document.md"
            path.write_bytes(b"old bytes")
            replacement = Path(temporary) / "document.md.tmp"
            replacement.write_bytes(b"new bytes")
            backup = Path(temporary) / "document.md.bak"
            real_sha256 = hashlib.sha256
            replaced: list[bool] = []

            def sha256_replacing_mid_read():
                digest = real_sha256()
                update = digest.update

                class Digest:
                    def update(self, chunk: bytes) -> None:
                        # The app's save lands while the harness holds the file open.
                        if not replaced:
                            replace_file(path, replacement, backup)
                            replaced.append(True)
                        update(chunk)

                    def hexdigest(self) -> str:
                        return digest.hexdigest()

                return Digest()

            with mock.patch.object(hashlib, "sha256", sha256_replacing_mid_read):
                read = runtime.sha256_file(path)

            self.assertEqual(replaced, [True])
            self.assertEqual(read, runtime.fingerprint_bytes(b"old bytes"))
            self.assertEqual(path.read_bytes(), b"new bytes")

    def test_a_missing_file_is_an_os_error(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            with self.assertRaises(FileNotFoundError):
                runtime.sha256_file(Path(temporary) / "missing.md")


class HarnessCleanupTests(unittest.TestCase):
    def test_cleanup_failure_still_cleans_other_owned_jobs(self) -> None:
        bad = mock.Mock()
        bad.cleanup.side_effect = runtime.HarnessFailure("PROCESS_JOB_QUIESCENCE_TIMEOUT")
        other = mock.Mock()
        harness = object.__new__(native_app.NativeHarness)
        harness.processes = [bad, other]

        with self.assertRaisesRegex(runtime.HarnessFailure, "PROCESS_JOB_QUIESCENCE_TIMEOUT"):
            harness.cleanup()

        other.cleanup.assert_called_once_with()


class PlatformAndExecutableTests(unittest.TestCase):
    def test_accepts_windows_11_x64_only(self) -> None:
        self.assertIsNone(runtime.platform_preflight_failure("Windows", 10, 22631, "AMD64", 64))
        self.assertEqual(
            runtime.platform_preflight_failure("Windows", 10, 19045, "AMD64", 64),
            "WINDOWS_11_REQUIRED",
        )
        self.assertEqual(
            runtime.platform_preflight_failure("Linux", 6, 0, "x86_64", 64),
            "WINDOWS_REQUIRED",
        )
        self.assertEqual(
            runtime.platform_preflight_failure("Windows", 10, 22631, "ARM64", 64),
            "WINDOWS_X64_REQUIRED",
        )

    def test_parses_amd64_pe32_plus(self) -> None:
        result = runtime.inspect_pe_bytes(minimal_pe())

        self.assertEqual(result["machine"], "x86_64")
        self.assertEqual(result["format"], "PE32+")

    def test_records_content_free_pe_section_sizes(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "test.exe"
            path.write_bytes(minimal_pe())

            self.assertEqual(
                runtime.inspect_pe_sections(path),
                [
                    {
                        "name": ".text",
                        "virtual_size": 123,
                        "raw_size": 512,
                        "characteristics": 0x60000020,
                    }
                ],
            )

    def test_rejects_non_x64_pe(self) -> None:
        with self.assertRaisesRegex(ValueError, "not AMD64 PE32"):
            runtime.inspect_pe_bytes(minimal_pe(machine=0x14C, magic=0x10B))

    def test_hash_comparison_fails_closed(self) -> None:
        self.assertIsNone(runtime.executable_hash_failure(HASH, HASH))
        self.assertEqual(
            runtime.executable_hash_failure("b" * 64, HASH), "EXECUTABLE_HASH_MISMATCH"
        )
        self.assertEqual(runtime.executable_hash_failure("short", HASH), "EXECUTABLE_HASH_INVALID")

    def test_maps_windows_launch_error_codes_without_exception_text(self) -> None:
        self.assertEqual(
            native_win32.launch_failure_code(OSError(2147942402, "The system cannot find the file specified.")),
            "PROCESS_LAUNCH_FILE_NOT_FOUND",
        )
        self.assertEqual(native_win32.launch_failure_code(OSError(5, "access denied")), "PROCESS_LAUNCH_ACCESS_DENIED")
        self.assertEqual(native_win32.launch_failure_code(OSError(999, "secret")), "PROCESS_LAUNCH_FAILED")


class OwnedProcessTests(unittest.TestCase):
    def test_active_process_ids_retries_with_a_larger_job_buffer(self) -> None:
        process = object.__new__(native_win32.OwnedProcess)
        process._job = 11
        process._closed = False
        calls = 0

        def query(_job, kind, buffer, _size, _returned):
            nonlocal calls
            self.assertEqual(kind, native_win32.JOB_OBJECT_BASIC_PROCESS_ID_LIST)
            calls += 1
            info = ctypes.cast(
                buffer, ctypes.POINTER(native_win32.JOBOBJECT_BASIC_PROCESS_ID_LIST)
            ).contents
            if calls == 1:
                info.NumberOfAssignedProcesses = 17
                info.NumberOfProcessIdsInList = 16
                return False
            info.NumberOfAssignedProcesses = 17
            info.NumberOfProcessIdsInList = 17
            process_ids = (ctypes.c_size_t * 17).from_buffer(
                buffer, ctypes.sizeof(wt.DWORD) * 2
            )
            for index in range(17):
                process_ids[index] = 100 + index
            return True

        process.win32 = SimpleNamespace(
            kernel32=SimpleNamespace(QueryInformationJobObject=query)
        )
        with mock.patch.object(
            ctypes, "get_last_error", return_value=native_win32.ERROR_MORE_DATA, create=True
        ):
            self.assertEqual(process.active_process_ids(), tuple(range(100, 117)))
        self.assertEqual(calls, 2)

    def test_visible_top_level_windows_include_all_processes_in_the_owned_job(self) -> None:
        windows = {101: (73, True), 102: (88, False), 103: (89, True)}
        win32 = object.__new__(native_win32.Win32)
        win32._enum_windows_proc = lambda callback: callback

        def process_id(hwnd, output):
            ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = windows[hwnd][0]
            return 1

        def enum_windows(callback, _lparam):
            for hwnd in windows:
                if not callback(hwnd, 0):
                    return False
            return True

        win32.user32 = SimpleNamespace(
            IsWindowVisible=lambda hwnd: windows[hwnd][1],
            GetWindowThreadProcessId=process_id,
            EnumWindows=enum_windows,
        )
        self.assertEqual(win32.visible_top_level_windows((73, 89)), (101, 103))

    def test_visible_top_level_windows_skip_a_window_that_disappears(self) -> None:
        windows = {101: 73, 102: 0, 103: 89}
        win32 = object.__new__(native_win32.Win32)
        win32._enum_windows_proc = lambda callback: callback

        def process_id(hwnd, output):
            ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = windows[hwnd]
            return 1 if windows[hwnd] else 0

        def enum_windows(callback, _lparam):
            for hwnd in windows:
                if not callback(hwnd, 0):
                    return False
            return True

        win32.user32 = SimpleNamespace(
            IsWindowVisible=lambda _hwnd: True,
            GetWindowThreadProcessId=process_id,
            EnumWindows=enum_windows,
        )
        self.assertEqual(win32.visible_top_level_windows((73, 89)), (101, 103))

    def test_task_dialogs_skip_a_window_that_disappears_before_the_process_query(self) -> None:
        process_ids = {101: 41, 102: 0, 103: 41}
        class_names = {
            101: native_win32.TASK_DIALOG_CLASS,
            102: native_win32.TASK_DIALOG_CLASS,
            103: "NshWindow",
        }
        win32 = object.__new__(native_win32.Win32)
        win32._enum_windows_proc = lambda callback: callback

        def process_id(hwnd, output):
            ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = process_ids[hwnd]
            return 1 if process_ids[hwnd] else 0

        def class_name(hwnd, buffer, _length):
            buffer.value = class_names[hwnd]
            return len(class_names[hwnd]) + 1

        def enum_windows(callback, _lparam):
            for hwnd in process_ids:
                if not callback(hwnd, 0):
                    return False
            return True

        win32.user32 = SimpleNamespace(
            GetWindow=lambda _hwnd, _index: 0,
            GetWindowThreadProcessId=process_id,
            IsWindowVisible=lambda _hwnd: True,
            GetClassNameW=class_name,
            EnumWindows=enum_windows,
        )
        self.assertEqual(win32.task_dialogs(41), [101])

    def test_task_dialogs_skip_a_window_that_disappears_before_the_class_query(self) -> None:
        class_names = {101: native_win32.TASK_DIALOG_CLASS, 102: None}
        win32 = object.__new__(native_win32.Win32)
        win32._enum_windows_proc = lambda callback: callback

        def process_id(_hwnd, output):
            ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = 41
            return 1

        def class_name(hwnd, buffer, _length):
            name = class_names[hwnd]
            if name is None:
                buffer.value = ""
                return 0
            buffer.value = name
            return len(name) + 1

        def enum_windows(callback, _lparam):
            for hwnd in class_names:
                if not callback(hwnd, 0):
                    return False
            return True

        win32.user32 = SimpleNamespace(
            GetWindow=lambda _hwnd, _index: 0,
            GetWindowThreadProcessId=process_id,
            IsWindowVisible=lambda _hwnd: True,
            IsWindow=lambda hwnd: hwnd != 102,
            GetClassNameW=class_name,
            EnumWindows=enum_windows,
        )
        self.assertEqual(win32.task_dialogs(41), [101])

    def test_task_dialogs_fail_closed_when_a_live_windows_class_is_unreadable(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        win32._enum_windows_proc = lambda callback: callback

        def process_id(_hwnd, output):
            ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = 41
            return 1

        def enum_windows(callback, _lparam):
            callback(101, 0)
            return True

        win32.user32 = SimpleNamespace(
            GetWindow=lambda _hwnd, _index: 0,
            GetWindowThreadProcessId=process_id,
            IsWindowVisible=lambda _hwnd: True,
            IsWindow=lambda _hwnd: True,
            GetClassNameW=lambda _hwnd, _buffer, _length: 0,
            EnumWindows=enum_windows,
        )
        with self.assertRaises(runtime.HarnessFailure) as raised:
            win32.task_dialogs(41)
        self.assertEqual(raised.exception.code, "TASK_DIALOG_CLASS_QUERY_FAILED")

    def test_window_facts_categorize_the_class_owner_and_process_image(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        calls: list[str] = []

        class User32:
            def GetWindowThreadProcessId(self, _hwnd, output):
                ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = 4242
                return 1

            def GetClassNameW(self, _hwnd, buffer, _length):
                buffer.value = "NshWindow"
                return len("NshWindow") + 1

            def GetWindow(self, _hwnd, index):
                calls.append(f"owner:{index}")
                return 73

        class Kernel32:
            def OpenProcess(self, access, inherit, pid):
                calls.append(f"open:{access}:{inherit}:{pid}")
                return 55

            def QueryFullProcessImageNameW(self, process, flags, buffer, _size):
                calls.append(f"image:{process}:{flags}")
                buffer.value = r"C:\Program Files\MarkTurbo\markturbo.exe"
                return 1

            def CloseHandle(self, handle):
                calls.append(f"close:{handle}")
                return 1

        win32.user32 = User32()
        win32.kernel32 = Kernel32()

        self.assertEqual(
            win32.window_facts(90, 73),
            {
                "category": "app_window",
                "owned_by_main": True,
                "process_image": "markturbo",
            },
        )
        self.assertEqual(
            calls,
            [
                f"owner:{native_win32.GW_OWNER}",
                f"open:{native_win32.PROCESS_QUERY_LIMITED_INFORMATION}:False:4242",
                "image:55:0",
                "close:55",
            ],
        )

    def test_window_facts_never_carry_a_raw_class_name_or_image_path(self) -> None:
        class_name = "\u4e2d\u6587 \u7c7b\u540d"
        image = "C:\\Users\\lhan\\AppData\\Local\\Temp\\secret viewer.exe"
        win32 = object.__new__(native_win32.Win32)
        user32 = SimpleNamespace()

        def process_id(_hwnd, output):
            ctypes.cast(output, ctypes.POINTER(wt.DWORD)).contents.value = 4242
            return 1

        def class_name_of(_hwnd, buffer, _length):
            buffer.value = class_name
            return len(class_name) + 1

        user32.GetWindowThreadProcessId = process_id
        user32.GetClassNameW = class_name_of
        user32.GetWindow = lambda _hwnd, _index: 0
        win32.user32 = user32
        win32.kernel32 = SimpleNamespace(
            OpenProcess=lambda *_args: 55,
            QueryFullProcessImageNameW=lambda _process, _flags, buffer, _size: (
                setattr(buffer, "value", image) or 1
            ),
            CloseHandle=lambda _handle: 1,
        )

        self.assertEqual(
            win32.window_facts(90, 73),
            {
                "category": "unknown",
                "owned_by_main": False,
                "process_image": "other",
            },
        )

    def test_window_fact_categories_cover_the_known_windows(self) -> None:
        cases = (
            (native_win32.WEBVIEW2_POPUP_CLASS, native_win32.WEBVIEW2_POPUP_PROCESS_IMAGE,
             "webview2_popup", "msedgewebview2"),
            (native_win32.TASK_DIALOG_CLASS, "markturbo.exe", "dialog", "markturbo"),
            (native_win32.NSH_WINDOW_CLASS, "other.exe", "app_window", "other"),
            (native_win32.WEBVIEW2_POPUP_CLASS, "other.exe", "unknown", "other"),
            (None, None, "unknown", "other"),
        )
        for class_name, image, category, image_category in cases:
            with self.subTest(class_name=class_name, image=image):
                self.assertEqual(native_win32.window_fact_category(class_name, image), category)
                self.assertEqual(native_win32.process_image_category(image), image_category)
                self.assertIn(category, native_win32.WINDOW_FACT_CATEGORIES)
                self.assertIn(image_category, native_win32.PROCESS_IMAGE_FACT_CATEGORIES)

    def test_window_facts_degrade_an_unreadable_field_to_a_category(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        process = mock.Mock(return_value=0)
        win32.kernel32 = SimpleNamespace(OpenProcess=process)
        win32.user32 = SimpleNamespace(
            GetWindowThreadProcessId=lambda _hwnd, _output: 0,
            GetClassNameW=lambda _hwnd, _buffer, _length: 0,
            GetWindow=lambda _hwnd, _index: 0,
        )

        self.assertEqual(
            win32.window_facts(90, 73),
            {"category": "unknown", "owned_by_main": False, "process_image": "other"},
        )
        process.assert_not_called()

    def test_process_image_without_a_queryable_handle_is_none(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        win32.kernel32 = SimpleNamespace(OpenProcess=lambda *_args: 0)

        self.assertIsNone(win32.process_image_name(4242))

    def test_launch_subscribes_and_assigns_before_resuming(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(Path(directory))
            app = launch_owned(harness)
            self.assertEqual(kernel.events, [
                "job", "limits", "port", "associate", "create-suspended", "assign", "resume",
            ])
            self.assertEqual(kernel.limit_flags, native_win32.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
            self.assertEqual(kernel.closed, [kernel.THREAD])
            self.assertIsNone(app.process.poll())
            harness.reap(app)
            self.assertFalse(kernel.descendant_alive)
            self.assertEqual(set(kernel.closed), kernel.opened)

    def test_exited_parent_does_not_skip_live_descendant_and_cleanup_is_idempotent(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(Path(directory))
            app = launch_owned(harness)
            kernel.parent_exited = True
            self.assertEqual(app.process.poll(), 0)
            self.assertTrue(kernel.descendant_alive)
            harness.reap(app)
            events = list(kernel.events)
            harness.reap(app)
            harness.cleanup()
            self.assertEqual(kernel.events, events)
            self.assertNotIn("close-window", events)
            self.assertEqual(events[-4:], [
                "terminate-job", "completion-6", "completion-7", "completion-4",
            ])
            self.assertFalse(kernel.descendant_alive)
            self.assertEqual(app.process.returncode, 0)
            self.assertCountEqual(kernel.closed, kernel.opened)
            self.assertTrue(all(0 < value <= 5000 for value in kernel.completion_timeouts))

    def test_parent_exit_code_and_intentional_crash_semantics_are_preserved(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(Path(directory))
            app = launch_owned(harness)
            harness.win32.terminate_process = lambda _pid: kernel.TerminateProcess(
                kernel.PROCESS, 0xDEAD
            )
            harness.terminate(app)
            self.assertEqual(app.process.returncode, 0xDEAD)
            with self.assertRaisesRegex(runtime.HarnessFailure, "PROCESS_EXIT_NONZERO"):
                harness.wait_process_exit(app)
            harness.reap(app)
            self.assertEqual(app.process.returncode, 0xDEAD)
            self.assertFalse(kernel.descendant_alive)

    def test_hung_parent_is_terminated_only_through_its_job(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(Path(directory), kernel=OwnedKernel("parent-close"))
            app = launch_owned(harness)
            harness.reap(app)
            self.assertEqual(app.process.returncode, 1)
            self.assertNotIn("terminate-parent", kernel.events)
            self.assertIn("completion-4", kernel.events)
            self.assertCountEqual(kernel.closed, kernel.opened)

    def test_every_startup_failure_closes_acquired_handles_before_ui(self) -> None:
        stages = (
            ("job", "PROCESS_JOB_CREATE_FAILED"),
            ("limits", "PROCESS_JOB_LIMIT_FAILED"),
            ("port", "PROCESS_JOB_PORT_CREATE_FAILED"),
            ("associate", "PROCESS_JOB_PORT_ASSOCIATE_FAILED"),
            ("create-suspended", "PROCESS_LAUNCH_ACCESS_DENIED"),
            ("assign", "PROCESS_JOB_ASSIGN_FAILED"),
            ("resume", "PROCESS_RESUME_FAILED"),
        )
        for stage, code in stages:
            with self.subTest(stage=stage), tempfile.TemporaryDirectory() as directory:
                harness, kernel = owned_harness(Path(directory), kernel=OwnedKernel(stage))
                with self.assertRaisesRegex(runtime.HarnessFailure, code):
                    launch_owned(harness)
                harness.cleanup()
                self.assertCountEqual(kernel.closed, kernel.opened)
                harness.application_class.assert_not_called()
                if stage == "assign":
                    self.assertNotIn("resume", kernel.events)
                    self.assertIn("terminate-parent", kernel.events)
                if stage == "resume":
                    self.assertIn("completion-4", kernel.events)

    def test_uia_startup_failure_retains_job_for_teardown(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(Path(directory))
            harness.win32.require_foreground.side_effect = runtime.HarnessBlocked(
                "FOREGROUND_PERMISSION_DENIED"
            )
            with self.assertRaisesRegex(runtime.HarnessBlocked, "FOREGROUND_PERMISSION_DENIED"):
                launch_owned(harness)
            kernel.parent_exited = True
            harness.cleanup()
            self.assertFalse(kernel.descendant_alive)
            self.assertIn("completion-4", kernel.events)
            self.assertCountEqual(kernel.closed, kernel.opened)

    def test_quiescence_errors_close_handles_and_remain_fail_closed_on_retry(self) -> None:
        for stage, code in (
            ("completion", "PROCESS_JOB_QUIESCENCE_TIMEOUT"),
            ("terminate-job", "PROCESS_JOB_TERMINATE_FAILED"),
        ):
            with self.subTest(stage=stage), tempfile.TemporaryDirectory() as directory:
                harness, kernel = owned_harness(Path(directory), kernel=OwnedKernel(stage))
                launch_owned(harness)
                with mock.patch.object(ctypes, "get_last_error", return_value=258, create=True):
                    with self.assertRaisesRegex(runtime.HarnessFailure, code):
                        harness.cleanup()
                self.assertCountEqual(kernel.closed, kernel.opened)
                events = list(kernel.events)
                with self.assertRaisesRegex(runtime.HarnessFailure, code):
                    harness.cleanup()
                self.assertEqual(kernel.events, events)
                with self.assertRaisesRegex(runtime.HarnessFailure, code):
                    harness.processes[0].poll()

    def test_interrupted_quiescence_closes_handles_without_allowing_later_success(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            harness, kernel = owned_harness(Path(directory))
            launch_owned(harness)
            kernel.GetQueuedCompletionStatus = mock.Mock(side_effect=KeyboardInterrupt)
            other = mock.Mock()
            harness.processes.append(other)
            with self.assertRaises(KeyboardInterrupt):
                harness.cleanup()
            self.assertCountEqual(kernel.closed, kernel.opened)
            other.cleanup.assert_called_once_with()
            with self.assertRaisesRegex(runtime.HarnessFailure, "CLEANUP_REAP_FAILED"):
                harness.cleanup()

    def test_suspended_native_creation_uses_only_explicit_standard_handles(self) -> None:
        api = mock.Mock()
        api.DUPLICATE_SAME_ACCESS = 2
        api.GetCurrentProcess.return_value = 70
        api.DuplicateHandle.side_effect = [81, 82]
        api.CreateProcess.return_value = (91, 92, 93, 94)
        crt = mock.Mock()
        crt.get_osfhandle.side_effect = [61, 62]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            spec = native_win32.LaunchSpec(("app.exe", "argument with spaces"), str(root), {"KEY": "value"}, root / "stderr.log")
            win32 = object.__new__(native_win32.Win32)
            with (
                mock.patch.dict(sys.modules, {"_winapi": api, "msvcrt": crt}),
                mock.patch.object(subprocess, "STARTUPINFO", SimpleNamespace, create=True),
                mock.patch.object(subprocess, "STARTF_USESTDHANDLES", 256, create=True),
            ):
                self.assertEqual(win32.create_suspended_process(spec), (91, 92, 93))
        args = api.CreateProcess.call_args.args
        self.assertEqual(args[:8], (
            "app.exe", 'app.exe "argument with spaces"', None, None, True,
            native_win32.CREATE_SUSPENDED, spec.env, spec.cwd,
        ))
        self.assertEqual(args[8].lpAttributeList, {"handle_list": [81, 82]})
        self.assertEqual((args[8].hStdInput, args[8].hStdOutput, args[8].hStdError), (81, 81, 82))
        self.assertEqual(api.CloseHandle.call_args_list, [mock.call(81), mock.call(82)])

    def test_native_creation_failure_closes_inheritable_standard_handles(self) -> None:
        for duplicate_failure in (False, True):
            with self.subTest(duplicate_failure=duplicate_failure), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                api = mock.Mock(DUPLICATE_SAME_ACCESS=2)
                api.DuplicateHandle.side_effect = [
                    81, OSError("duplicate failure") if duplicate_failure else 82,
                ]
                api.CreateProcess.side_effect = OSError("creation failure")
                win32 = object.__new__(native_win32.Win32)
                spec = native_win32.LaunchSpec(("absent.exe",), str(root), {}, root / "stderr.log")
                with (
                    mock.patch.dict(sys.modules, {"_winapi": api, "msvcrt": mock.Mock()}),
                    mock.patch.object(subprocess, "STARTUPINFO", SimpleNamespace, create=True),
                    mock.patch.object(subprocess, "STARTF_USESTDHANDLES", 256, create=True),
                    self.assertRaises(OSError),
                ):
                    win32.create_suspended_process(spec)
                expected = [mock.call(81)] if duplicate_failure else [mock.call(81), mock.call(82)]
                self.assertEqual(api.CloseHandle.call_args_list, expected)


class ClipboardOpenRetryTests(unittest.TestCase):
    """Another process holding the clipboard for a moment is contention, not an
    unavailable clipboard: the open is retried until a deadline."""

    def fake_clock(self) -> tuple[list[float], Any, Any]:
        now = [0.0]
        return now, (lambda: now[0]), (lambda seconds: now.__setitem__(0, now[0] + seconds))

    def test_a_briefly_held_clipboard_opens_on_a_retry(self) -> None:
        attempts = iter([False, False, True])
        _, clock, sleep = self.fake_clock()
        self.assertEqual(
            native_win32.open_clipboard_with_retry(
                lambda: next(attempts), lambda: True, clock=clock, sleep=sleep
            ),
            3,
        )

    def test_a_clipboard_held_past_the_deadline_blocks_with_content_free_diagnostics(self) -> None:
        now, clock, sleep = self.fake_clock()
        calls = []

        def held() -> bool:
            calls.append(now[0])
            return False

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.open_clipboard_with_retry(held, lambda: True, clock=clock, sleep=sleep)

        self.assertEqual(raised.exception.code, "CLIPBOARD_UNAVAILABLE")
        self.assertEqual(
            raised.exception.diagnostics,
            {"clipboard_open_attempts": len(calls), "clipboard_owner_window_present": True},
        )
        # The whole ~3 s window is retried, not a single attempt.
        self.assertEqual(native_win32.CLIPBOARD_OPEN_TIMEOUT_SECONDS, 3.0)
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_OPEN_TIMEOUT_SECONDS)
        self.assertGreater(len(calls), 100)


class ClipboardSettlementTests(unittest.TestCase):
    """A write is verified only after the clipboard's change count settles."""

    def fake_clock(self) -> tuple[list[float], Any, Any]:
        now = [0.0]
        return now, (lambda: now[0]), (lambda seconds: now.__setitem__(0, now[0] + seconds))

    def test_a_write_is_verified_after_the_sequence_number_settles(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        retries = native_win32.write_clipboard_text_verified(
            "sentinel",
            write,
            lambda _timeout=None: clipboard[0],
            lambda: sequence[0],
            clock=clock,
            sleep=sleep,
        )

        self.assertEqual((retries, writes, clipboard[0]), (0, ["sentinel"], "sentinel"))
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_SETTLE_SECONDS)
        self.assertLess(now[0], native_win32.CLIPBOARD_SETTLE_TIMEOUT_SECONDS)

    def test_the_verify_shares_one_deadline_with_the_open_and_read(self) -> None:
        now, clock, sleep = self.fake_clock()
        clipboard: list[str | None] = [None]
        write_timeouts: list[float | None] = []
        read_timeouts: list[float | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            write_timeouts.append(timeout)
            now[0] += 2.9
            clipboard[0] = value

        def read(timeout: float | None = None) -> str | None:
            read_timeouts.append(timeout)
            now[0] += 2.9
            return clipboard[0]

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: 5, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(write_timeouts, [native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS])
        self.assertAlmostEqual(read_timeouts[0], 1.94, places=6)
        self.assertGreater(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)

    def test_a_settle_that_never_quiets_is_a_failed_attempt_never_a_read(self) -> None:
        now, clock, sleep = self.fake_clock()
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        reads: list[object] = []
        moves = [0]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value

        def moving() -> int:
            moves[0] += 1
            return moves[0]

        def read(timeout: float | None = None) -> str | None:
            reads.append(timeout)
            return clipboard[0]

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, moving, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(reads, [])
        self.assertEqual(len(writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS - 1)
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_SETTLE_TIMEOUT_SECONDS)
        self.assertLessEqual(
            now[0],
            native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS + native_win32.CLIPBOARD_SETTLE_POLL_SECONDS,
        )

    def test_a_relay_that_replaces_the_write_costs_one_rewrite_and_is_counted(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        replacements = [1]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str | None:
            if replacements[0]:
                replacements[0] -= 1
                clipboard[0] = "relay content"
                sequence[0] += 1
            return clipboard[0]

        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            retries = native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
            )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual((retries, writes), (1, ["sentinel", "sentinel"]))
        self.assertEqual(clipboard[0], "sentinel")
        self.assertEqual(metrics.counters["clipboard_retries"], 1)

    def test_a_sequence_that_moves_during_the_verify_read_costs_one_rewrite(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        reads: list[object] = []
        tampered = [1]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            if tampered[0]:
                tampered[0] -= 1
                sequence[0] += 1
                now[0] += 0.22
            return "sentinel"

        retries = native_win32.write_clipboard_text_verified(
            "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
        )

        self.assertEqual((retries, writes), (1, ["sentinel", "sentinel"]))
        self.assertEqual(len(reads), 2)
        self.assertEqual(clipboard[0], "sentinel")

    def test_a_read_that_fails_transiently_costs_one_retry(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        failures = [1]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str | None:
            if failures[0]:
                failures[0] -= 1
                raise runtime.HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")
            return clipboard[0]

        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            retries = native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
            )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(
            (retries, writes, clipboard[0]), (1, ["sentinel", "sentinel"], "sentinel")
        )
        self.assertEqual(metrics.counters["clipboard_retries"], 1)

    def test_a_read_that_fails_with_another_code_still_blocks(self) -> None:
        now, clock, sleep = self.fake_clock()
        writes: list[str | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)

        def read(timeout: float | None = None) -> str | None:
            raise runtime.HarnessBlocked("CLIPBOARD_CONTAINS_NON_TEXT")

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, lambda: 5, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_CONTAINS_NON_TEXT")
        self.assertEqual(len(writes), 1)

    def test_a_write_the_relay_keeps_replacing_blocks_after_the_attempt_budget(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [11]
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value
            sequence[0] += 1

        def read(timeout: float | None = None) -> str | None:
            clipboard[0] = "relay content"
            sequence[0] += 1
            return clipboard[0]

        metrics = runtime.RunMetrics()
        token = runtime._ACTIVE_METRICS.set(metrics)
        try:
            with self.assertRaises(runtime.HarnessBlocked) as raised:
                native_win32.write_clipboard_text_verified(
                    "sentinel", write, read, lambda: sequence[0], clock=clock, sleep=sleep
                )
        finally:
            runtime._ACTIVE_METRICS.reset(token)

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertEqual(len(writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)
        self.assertEqual(
            metrics.counters["clipboard_retries"], native_win32.CLIPBOARD_VERIFY_ATTEMPTS - 1
        )

    def test_a_write_the_relay_keeps_replacing_ends_at_the_time_budget(self) -> None:
        now, clock, sleep = self.fake_clock()
        clipboard: list[str | None] = [None]
        writes: list[str | None] = []
        moves = [0]

        def write(value: str | None, timeout: float | None = None) -> None:
            writes.append(value)
            clipboard[0] = value

        def moving() -> int:
            moves[0] += 1
            return moves[0]

        def read(timeout: float | None = None) -> str | None:
            clipboard[0] = "relay content"
            return clipboard[0]

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.write_clipboard_text_verified(
                "sentinel", write, read, moving, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_TEXT_READ_FAILED")
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)
        self.assertLess(len(writes), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)

    def test_a_settled_read_retries_a_transiently_empty_clipboard(self) -> None:
        now, clock, sleep = self.fake_clock()
        values = iter([None, "user clipboard"])
        reads: list[object] = []

        def read(timeout: float | None = None) -> str | None:
            reads.append(None)
            return next(values)

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertEqual(value, "user clipboard")
        self.assertEqual(len(reads), 2)

    def test_a_snapshot_read_that_fails_transiently_reads_the_text(self) -> None:
        now, clock, sleep = self.fake_clock()
        failures = [1]
        reads: list[object] = []

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            if failures[0]:
                failures[0] -= 1
                raise runtime.HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")
            return "user clipboard"

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertEqual(value, "user clipboard")
        self.assertEqual(len(reads), 2)

    def test_a_snapshot_read_that_keeps_failing_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            raise runtime.HarnessBlocked("CLIPBOARD_TEXT_READ_FAILED")

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)

    def test_a_snapshot_read_that_fails_with_another_code_still_blocks(self) -> None:
        now, clock, sleep = self.fake_clock()

        def read(timeout: float | None = None) -> str:
            raise runtime.HarnessBlocked("CLIPBOARD_CONTAINS_NON_TEXT")

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            native_win32.read_clipboard_text_settled(
                read, sequence=lambda: 5, clock=clock, sleep=sleep
            )

        self.assertEqual(raised.exception.code, "CLIPBOARD_CONTAINS_NON_TEXT")

    def test_a_settled_read_retries_a_sequence_that_moves_during_the_read(self) -> None:
        now, clock, sleep = self.fake_clock()
        sequence = [5]
        clipboard: list[str | None] = ["user clipboard"]
        moved = [False]

        reads: list[object] = []

        def read(timeout: float | None = None) -> str | None:
            reads.append(timeout)
            if not moved[0]:
                moved[0] = True
                now[0] += 0.22
                sequence[0] += 1
            return clipboard[0]

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: sequence[0], clock=clock, sleep=sleep
        )

        self.assertEqual(value, "user clipboard")
        self.assertEqual(len(reads), 2)

    def test_a_non_empty_read_at_the_deadline_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> str:
            reads.append(timeout)
            now[0] = native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS + 0.02
            return "relay text"

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)

    def test_a_clipboard_with_no_text_reads_as_none_not_a_failure(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(None)

        self.assertIsNone(
            native_win32.read_clipboard_text_settled(
                read, sequence=lambda: 5, clock=clock, sleep=sleep
            )
        )
        self.assertEqual(len(reads), native_win32.CLIPBOARD_VERIFY_ATTEMPTS)

    def test_a_transiently_empty_read_that_then_never_settles_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        moved = [False]
        calls = [0]

        def sequence() -> int:
            calls[0] += 1
            return calls[0] if moved[0] else 5

        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(timeout)
            moved[0] = True

        value = native_win32.read_clipboard_text_settled(
            read, sequence=sequence, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)

    def test_an_empty_read_that_exhausts_the_budget_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(timeout)
            now[0] = native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS - 0.15

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)

    def test_a_transiently_empty_read_at_the_deadline_reads_as_unknown(self) -> None:
        now, clock, sleep = self.fake_clock()
        reads: list[object] = []

        def read(timeout: float | None = None) -> None:
            reads.append(timeout)
            now[0] = native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS + 0.02

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: 5, clock=clock, sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(len(reads), 1)

    def test_a_snapshot_that_never_settles_reads_as_unknown_not_empty(self) -> None:
        now = [0.0]
        sequence = [0]

        def sleep(seconds: float) -> None:
            now[0] += seconds
            sequence[0] += 1

        reads: list[object] = []

        def read(timeout: float | None = None) -> str | None:
            reads.append(timeout)
            return "intermediate text"

        value = native_win32.read_clipboard_text_settled(
            read, sequence=lambda: sequence[0], clock=lambda: now[0], sleep=sleep
        )

        self.assertIs(value, native_win32.CLIPBOARD_SNAPSHOT_UNKNOWN)
        self.assertEqual(reads, [])
        self.assertGreaterEqual(now[0], native_win32.CLIPBOARD_VERIFY_TIMEOUT_SECONDS)


class ExecutionStateTests(unittest.TestCase):
    def test_the_run_keeps_the_display_on_and_releases_it(self) -> None:
        calls: list[int] = []
        win32 = object.__new__(native_win32.Win32)
        win32.kernel32 = SimpleNamespace(
            SetThreadExecutionState=lambda flags: calls.append(flags) or native_win32.ES_CONTINUOUS
        )

        win32.keep_display_awake()
        win32.allow_display_sleep()

        self.assertEqual(
            calls,
            [
                native_win32.ES_CONTINUOUS | native_win32.ES_DISPLAY_REQUIRED | native_win32.ES_SYSTEM_REQUIRED,
                native_win32.ES_CONTINUOUS,
            ],
        )

    def test_a_refused_execution_state_blocks(self) -> None:
        win32 = object.__new__(native_win32.Win32)
        win32.kernel32 = SimpleNamespace(SetThreadExecutionState=lambda _flags: 0)

        with self.assertRaises(runtime.HarnessBlocked) as raised:
            win32.keep_display_awake()
        self.assertEqual(raised.exception.code, "EXECUTION_STATE_REQUEST_FAILED")
