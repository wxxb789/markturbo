"""SHA-256-verified installer for the pinned nsh CLI, for CI.

The version must equal the nsh crate pin in `crates/mt-app/Cargo.toml`.
"""

from __future__ import annotations

import hashlib
import os
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from pathlib import Path

NSH_VERSION = "0.12.0"
RELEASE_BASE_URL = f"https://github.com/longbridge/nsh/releases/download/v{NSH_VERSION}"
# Digests of the v0.12.0 GitHub release assets.
ASSETS = {
    "linux": (
        "nsh-linux-x86_64.tar.gz",
        "51bfac1ad4a0cda659142aa786fb90de2f141ef26c8c93571348c13a9a693cb0",
    ),
    "win32": (
        "nsh-windows-x86_64.zip",
        "d2301b25c0356f74ff3fdbcf738a527f0eaec168ede43b5263639e7460073430",
    ),
}


def install(destination: Path) -> Path:
    filename, expected = ASSETS[sys.platform]
    destination.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temporary:
        archive = Path(temporary) / filename
        urllib.request.urlretrieve(f"{RELEASE_BASE_URL}/{filename}", archive)
        actual = hashlib.sha256(archive.read_bytes()).hexdigest()
        if actual != expected:
            raise SystemExit(f"checksum mismatch for {filename}: {actual}")
        if filename.endswith(".zip"):
            with zipfile.ZipFile(archive) as bundle:
                bundle.extractall(destination)
        else:
            with tarfile.open(archive) as bundle:
                bundle.extractall(destination, filter="data")
    name = "nsh.exe" if sys.platform == "win32" else "nsh"
    found = sorted(path for path in destination.rglob(name) if path.is_file())
    if not found:
        raise SystemExit(f"{filename} holds no {name}")
    return found[0]


def main() -> None:
    root = Path(os.environ.get("RUNNER_TEMP") or tempfile.gettempdir())
    binary = install(root / f"nsh-{NSH_VERSION}")
    if github_path := os.environ.get("GITHUB_PATH"):
        with open(github_path, "a", encoding="utf-8") as handle:
            handle.write(f"{binary.parent}\n")
    print(binary)


if __name__ == "__main__":
    main()
