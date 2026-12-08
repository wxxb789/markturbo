"""Capture the Goal 09 Windows visual-acceptance matrix from a release build."""

from __future__ import annotations

import argparse
import json
import os
import shutil
import sys
import tempfile
from collections.abc import Sequence
from dataclasses import asdict
from pathlib import Path
from typing import Any

from ..app import REQUEST_SENT_TIMEOUT_SECONDS
from ..runtime import HarnessBlocked, safe_exception_name, wait_until
from ..selectors import CJK_OPTICS_VARIANTS
from ..win32 import Win32, load_pywinauto
from .capture import (
    AppWindow,
    CdpError,
    WebSocket,
    area,
    capture_window,
    cdp_page_png,
    cdp_page_target,
    composite_web,
    dpi_awareness,
    free_port,
    web_content_present,
)
from .harness import (
    VisualHarness,
    capture_cell,
    child_environment,
    companion_font_data_dir,
    remove_profile,
    require_companion_font_loaded,
    seed_companion_font,
    stop_profile_browsers,
)
from .matrix import (
    ACTIONABLE_ROLES,
    AGENTS_TEXT,
    CJK_COMPANION_FONT_LOADED,
    CJK_COMPANION_FONT_NAME,
    CJK_COMPANION_FONT_UNAVAILABLE,
    CJK_OPTICS_ENV,
    CJK_OPTICS_STATE,
    CONFLICT_EDIT_TEXT,
    CONTEXT_SOURCE_TOGGLE,
    EMPTY_STATES,
    EXTERNAL_TEXT,
    LANGUAGES,
    MODES,
    NEW_DOCUMENT_TEXT,
    ORDINARY_EDIT_TEXT,
    PLAN_HEADING,
    PLAN_NAME,
    PLAN_TEXT,
    PROFILE_REMOVAL_SECONDS,
    RECEIPT_SCHEMA,
    REVIEW_ANSWER_TIMEOUT_SECONDS,
    REVIEW_FIRST_QUESTION,
    REVIEW_HOLD_SECONDS,
    REVIEW_JSON,
    REVIEW_MODEL,
    REVIEW_PROVIDER,
    REVIEW_QUESTIONS,
    REVIEW_STATES,
    SCHEMA,
    SETTLE_SECONDS,
    STALE_EDIT_TEXT,
    STATES,
    THEME_BACKGROUNDS,
    UI_TIMEOUT,
    UNTITLED,
    VIEWPORTS,
    VK_END,
    Cell,
    ReviewServer,
    SourceBinding,
    VisualFailure,
    cjk_optics_cell,
    color_distance,
    credential_identity,
    executable_binding,
    expected_background,
    fixture,
    git,
    matrix_cells,
    physical_viewport,
    review_response_body,
    source_binding,
    state_code,
    utc_now,
    write_settings,
)

DEBUG = False


def parse_csv(value: str, allowed: Sequence[str]) -> list[str]:
    selected = [item.strip() for item in value.split(",") if item.strip()]
    unknown = [item for item in selected if item not in allowed]
    if unknown:
        raise argparse.ArgumentTypeError(f"unknown value(s): {', '.join(unknown)}")
    return selected


def parser() -> argparse.ArgumentParser:
    result = argparse.ArgumentParser(
        prog="mt.py visual",
        description="Capture the Goal 09 matrix or Goal 17 CJK optics comparison.",
    )
    result.add_argument("--exe", required=True, type=Path)
    result.add_argument("--out", required=True, type=Path)
    result.add_argument("--states", default=",".join(STATES))
    result.add_argument("--languages", default=",".join(LANGUAGES))
    result.add_argument("--viewports", default=",".join(VIEWPORTS))
    result.add_argument("--modes", default=",".join(MODES))
    result.add_argument(
        "--goal17-cjk-optics",
        action="store_true",
        help="capture the three CJK optical-size variants side by side",
    )
    result.add_argument(
        "--allow-dirty",
        action="store_true",
        help="capture from a dirty worktree and bind the generated tree hash",
    )
    result.add_argument("--debug", action="store_true", help=argparse.SUPPRESS)
    return result


def main(argv: Sequence[str] | None = None) -> int:
    if sys.platform != "win32":
        print("error: native visual capture requires Windows", file=sys.stderr)
        return 2
    arguments = parser().parse_args(argv)
    global DEBUG
    DEBUG = bool(arguments.debug)
    try:
        states = parse_csv(arguments.states, STATES)
        languages = parse_csv(arguments.languages, LANGUAGES)
        viewports = parse_csv(arguments.viewports, tuple(VIEWPORTS))
        modes = parse_csv(arguments.modes, MODES)
        source = source_binding(require_clean=not arguments.allow_dirty)
        executable = executable_binding(arguments.exe)
    except (VisualFailure, argparse.ArgumentTypeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    if not states or not languages or not viewports or not modes:
        print("error: each matrix axis needs at least one value", file=sys.stderr)
        return 1
    out = arguments.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    try:
        win32 = Win32()
        parent_context = win32.security_context(os.getpid())
        ui_types = load_pywinauto()
    except HarnessBlocked as error:
        print(f"error: {error.code}", file=sys.stderr)
        return 2
    except Exception as error:  # noqa: BLE001
        print(f"error: Windows APIs unavailable: {safe_exception_name(error)}", file=sys.stderr)
        return 2
    cells = (
        [cjk_optics_cell()]
        if arguments.goal17_cjk_optics
        else matrix_cells(states, languages, viewports, modes)
    )
    summary: dict[str, Any] = {
        "schema": SCHEMA,
        "started_at": utc_now(),
        "source": asdict(source),
        "executable": executable,
        "cells": [],
    }
    win32.keep_display_awake()
    try:
        for index, cell in enumerate(cells, 1):
            print(f"[{index}/{len(cells)}] {cell.cell_id}", flush=True)
            receipt = capture_cell(
                win32,
                arguments.exe.resolve(),
                out,
                cell,
                source,
                executable,
                ui_types,
                parent_context,
            )
            if receipt["status"] != "CAPTURED":
                print(f"  {receipt.get('reason_code')}", flush=True)
            summary["cells"].append(
                {
                    "cell_id": cell.cell_id,
                    "status": receipt["status"],
                    "reason_code": receipt.get("reason_code"),
                }
            )
    finally:
        win32.allow_display_sleep()
    captured = sum(item["status"] == "CAPTURED" for item in summary["cells"])
    blocked = sum(item["status"] == "BLOCKED" for item in summary["cells"])
    failed = sum(item["status"] == "FAILED" for item in summary["cells"])
    summary["status"] = (
        "PASS"
        if captured == len(cells)
        else "BLOCKED"
        if blocked and not failed and arguments.goal17_cjk_optics
        else "FAIL"
    )
    summary["completed_at"] = utc_now()
    summary_counts = {
        "cell_count": len(cells),
        "captured_count": captured,
        "failed_count": failed if arguments.goal17_cjk_optics else len(cells) - captured,
    }
    if arguments.goal17_cjk_optics:
        summary_counts["blocked_count"] = blocked
    summary["summary"] = summary_counts
    (out / "matrix.json").write_text(
        json.dumps(summary, indent=2, sort_keys=True, ensure_ascii=True) + "\n",
        encoding="utf-8",
    )
    print(f"{summary['status']}: {captured}/{len(cells)} captured", flush=True)
    return {"PASS": 0, "FAIL": 1, "BLOCKED": 2}[summary["status"]]


__all__ = [
    "ACTIONABLE_ROLES",
    "AGENTS_TEXT",
    "AppWindow",
    "CJK_COMPANION_FONT_LOADED",
    "CJK_COMPANION_FONT_NAME",
    "CJK_COMPANION_FONT_UNAVAILABLE",
    "CJK_OPTICS_ENV",
    "CJK_OPTICS_STATE",
    "CJK_OPTICS_VARIANTS",
    "CONFLICT_EDIT_TEXT",
    "CONTEXT_SOURCE_TOGGLE",
    "CdpError",
    "Cell",
    "DEBUG",
    "EMPTY_STATES",
    "EXTERNAL_TEXT",
    "LANGUAGES",
    "MODES",
    "NEW_DOCUMENT_TEXT",
    "ORDINARY_EDIT_TEXT",
    "PLAN_HEADING",
    "PLAN_NAME",
    "PLAN_TEXT",
    "PROFILE_REMOVAL_SECONDS",
    "RECEIPT_SCHEMA",
    "REQUEST_SENT_TIMEOUT_SECONDS",
    "REVIEW_ANSWER_TIMEOUT_SECONDS",
    "REVIEW_FIRST_QUESTION",
    "REVIEW_HOLD_SECONDS",
    "REVIEW_JSON",
    "REVIEW_MODEL",
    "REVIEW_PROVIDER",
    "REVIEW_QUESTIONS",
    "REVIEW_STATES",
    "ReviewServer",
    "SCHEMA",
    "SETTLE_SECONDS",
    "STALE_EDIT_TEXT",
    "STATES",
    "SourceBinding",
    "THEME_BACKGROUNDS",
    "UI_TIMEOUT",
    "UNTITLED",
    "VIEWPORTS",
    "VK_END",
    "VisualFailure",
    "VisualHarness",
    "WebSocket",
    "area",
    "capture_cell",
    "capture_window",
    "cdp_page_png",
    "cdp_page_target",
    "child_environment",
    "cjk_optics_cell",
    "color_distance",
    "companion_font_data_dir",
    "composite_web",
    "credential_identity",
    "dpi_awareness",
    "executable_binding",
    "expected_background",
    "fixture",
    "free_port",
    "git",
    "main",
    "matrix_cells",
    "parse_csv",
    "parser",
    "physical_viewport",
    "remove_profile",
    "require_companion_font_loaded",
    "review_response_body",
    "seed_companion_font",
    "shutil",
    "source_binding",
    "state_code",
    "stop_profile_browsers",
    "tempfile",
    "utc_now",
    "wait_until",
    "web_content_present",
    "write_settings",
]
