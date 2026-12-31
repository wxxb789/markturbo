"""Build the TSX bundle a shipped executable embeds (`--features embedded-ui`)."""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
from pathlib import Path
from typing import Any

from lib.install_nsh import NSH_VERSION


APP = Path(__file__).resolve().parents[2] / "crates" / "mt-app"
BUNDLE = APP / ".nsh" / "out" / "bundle.nshc"


class UiBundleError(RuntimeError):
    pass


def _run(command: list[str], **options: Any) -> subprocess.CompletedProcess[str]:
    # nsh compiles mt-app in a workspace that does not keep every version of
    # the root lock, so its build scripts get no signing credentials.
    env = {
        name: value
        for name, value in os.environ.items()
        if not name.startswith(("MARKTURBO_SIGN_", "SIGNING_PFX_"))
    }
    try:
        return subprocess.run(command, text=True, check=True, env=env, **options)
    except (OSError, subprocess.CalledProcessError) as error:
        raise UiBundleError(f"{Path(command[0]).name} failed: {error}") from None


def build() -> Path:
    nsh = shutil.which("nsh")
    if nsh is None:
        raise UiBundleError(f"nsh {NSH_VERSION} was not found on PATH")
    version = _run([nsh, "--version"], capture_output=True).stdout
    if version.split()[1:2] != [NSH_VERSION]:
        raise UiBundleError(f"the bytecode needs nsh {NSH_VERSION}, not {version.strip()}")
    # build.rs compares modification times, and nsh may leave an unchanged
    # output untouched.
    BUNDLE.unlink(missing_ok=True)
    _run([nsh, "build", "App.tsx", "--release"], cwd=APP)
    if not BUNDLE.is_file():
        raise UiBundleError(f"nsh build wrote no {BUNDLE.name}")
    return BUNDLE


def main() -> int:
    try:
        print(build())
    except UiBundleError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
