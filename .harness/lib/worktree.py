"""Stage the in-scope working tree (tracked + untracked-non-ignored files)."""

from __future__ import annotations

import os
import shutil
from pathlib import Path

from .proc import canonical_path, run_cmd

GIT_TIMEOUT_SECS = 120.0


def list_working_tree_paths(root: Path) -> tuple[list[str], str | None]:
    """Return tracked + untracked-non-ignored repo-relative paths via git ls-files."""
    outcome = run_cmd(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=root,
        timeout=GIT_TIMEOUT_SECS,
    )
    if outcome.setup_error:
        return [], outcome.stderr
    if outcome.returncode != 0:
        detail = (
            outcome.timeout_detail
            if outcome.timed_out
            else f"git ls-files failed (exit {outcome.returncode})"
        )
        return [], detail
    paths = list(dict.fromkeys(p for p in outcome.stdout.split("\0") if p))
    return paths, None


def _link_or_copy(src: Path, dst: Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    if dst.is_symlink() or dst.exists():
        dst.unlink()
    try:
        os.link(src, dst)
    except OSError:
        shutil.copy2(src, dst)


def stage_working_tree(root: Path, dest: Path) -> str | None:
    """Materialize tracked + untracked-non-ignored existing files into ``dest``."""
    root = Path(canonical_path(root))
    paths, error = list_working_tree_paths(root)
    if error is not None:
        return error
    dest.mkdir(parents=True, exist_ok=True)
    for relpath in paths:
        src_path = root / relpath
        if src_path.is_symlink():
            continue
        if not src_path.is_file():
            continue
        resolved = Path(canonical_path(src_path))
        if resolved.is_file():
            _link_or_copy(resolved, dest / relpath)
    return None
