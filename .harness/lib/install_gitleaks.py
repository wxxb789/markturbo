"""Cross-platform, SHA-256-verified gitleaks installer for CI and local setup.

Downloads the pinned gitleaks release archive for the active OS/architecture,
verifies its SHA-256 digest against hardcoded release checksums, extracts only
the ``gitleaks`` binary using Python stdlib (``tarfile`` / ``zipfile``), places
it in the target bin directory, and appends that directory to ``GITHUB_PATH``
when running in GitHub Actions.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import platform
import shutil
import stat
import sys
import tarfile
import tempfile
import urllib.request
import zipfile
from dataclasses import dataclass
from pathlib import Path

GITLEAKS_VERSION = "8.30.1"
RELEASE_BASE_URL = (
    f"https://github.com/gitleaks/gitleaks/releases/download/v{GITLEAKS_VERSION}"
)


@dataclass(frozen=True)
class ReleaseAsset:
    filename: str
    sha256: str
    archive_format: str  # "tar.gz" or "zip"
    binary_name: str


# SHA-256 digests from official gitleaks v8.30.1 release assets
# (gitleaks_8.30.1_checksums.txt / GitHub release asset digests).
ASSETS: dict[tuple[str, str], ReleaseAsset] = {
    ("linux", "x64"): ReleaseAsset(
        f"gitleaks_{GITLEAKS_VERSION}_linux_x64.tar.gz",
        "551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb",
        "tar.gz",
        "gitleaks",
    ),
    ("linux", "arm64"): ReleaseAsset(
        f"gitleaks_{GITLEAKS_VERSION}_linux_arm64.tar.gz",
        "e4a487ee7ccd7d3a7f7ec08657610aa3606637dab924210b3aee62570fb4b080",
        "tar.gz",
        "gitleaks",
    ),
    ("darwin", "x64"): ReleaseAsset(
        f"gitleaks_{GITLEAKS_VERSION}_darwin_x64.tar.gz",
        "dfe101a4db2255fc85120ac7f3d25e4342c3c20cf749f2c20a18081af1952709",
        "tar.gz",
        "gitleaks",
    ),
    ("darwin", "arm64"): ReleaseAsset(
        f"gitleaks_{GITLEAKS_VERSION}_darwin_arm64.tar.gz",
        "b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5",
        "tar.gz",
        "gitleaks",
    ),
    ("windows", "x64"): ReleaseAsset(
        f"gitleaks_{GITLEAKS_VERSION}_windows_x64.zip",
        "d29144deff3a68aa93ced33dddf84b7fdc26070add4aa0f4513094c8332afc4e",
        "zip",
        "gitleaks.exe",
    ),
    ("windows", "arm64"): ReleaseAsset(
        f"gitleaks_{GITLEAKS_VERSION}_windows_arm64.zip",
        "b95f5e4f5c425cedca7ee203d9afd29597e692c4924a12ed42f970537c72cc0f",
        "zip",
        "gitleaks.exe",
    ),
}


def detect_target(
    system_name: str | None = None, machine_name: str | None = None
) -> tuple[str, str]:
    raw_sys = (system_name or platform.system()).strip().lower()
    if raw_sys.startswith("linux"):
        os_key = "linux"
    elif raw_sys in {"darwin", "macos"}:
        os_key = "darwin"
    elif raw_sys.startswith("win") or raw_sys in {"msys", "cygwin"}:
        os_key = "windows"
    else:
        raise ValueError(f"unsupported OS for gitleaks install: {raw_sys!r}")

    raw_arch = (machine_name or platform.machine()).strip().lower()
    if raw_arch in {"x86_64", "amd64", "x64"}:
        arch_key = "x64"
    elif raw_arch in {"aarch64", "arm64"}:
        arch_key = "arm64"
    else:
        raise ValueError(f"unsupported architecture for gitleaks install: {raw_arch!r}")

    return os_key, arch_key


def asset_for_target(
    system_name: str | None = None, machine_name: str | None = None
) -> ReleaseAsset:
    key = detect_target(system_name, machine_name)
    asset = ASSETS.get(key)
    if asset is None:
        raise ValueError(f"no pinned gitleaks asset for {key}")
    return asset


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def verify_sha256(path: Path, expected: str) -> None:
    actual = sha256_file(path)
    if actual.lower() != expected.lower():
        raise RuntimeError(
            f"SHA-256 mismatch for {path.name}: expected {expected}, got {actual}"
        )


def extract_binary(archive_path: Path, asset: ReleaseAsset, dest_dir: Path) -> Path:
    """Extract only the pinned gitleaks binary from a verified archive."""
    dest_dir.mkdir(parents=True, exist_ok=True)
    target = dest_dir / asset.binary_name
    tmp_target = dest_dir / f".{asset.binary_name}.tmp"
    extracted = False

    if asset.archive_format == "tar.gz":
        with tarfile.open(archive_path, "r:gz") as tar:
            for member in tar.getmembers():
                if not member.isfile():
                    continue
                if Path(member.name).name != asset.binary_name:
                    continue
                stream = tar.extractfile(member)
                if stream is None:
                    continue
                with stream, tmp_target.open("wb") as out:
                    shutil.copyfileobj(stream, out)
                extracted = True
                break
    elif asset.archive_format == "zip":
        with zipfile.ZipFile(archive_path, "r") as zf:
            for info in zf.infolist():
                if info.is_dir():
                    continue
                if Path(info.filename).name != asset.binary_name:
                    continue
                with zf.open(info, "r") as stream, tmp_target.open("wb") as out:
                    shutil.copyfileobj(stream, out)
                extracted = True
                break
    else:
        raise ValueError(f"unsupported archive format: {asset.archive_format!r}")

    if not extracted:
        tmp_target.unlink(missing_ok=True)
        raise RuntimeError(f"archive {archive_path.name} did not contain {asset.binary_name}")

    os.replace(tmp_target, target)
    if os.name != "nt":
        target.chmod(target.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return target


def default_install_dir() -> Path:
    runner_temp = os.environ.get("RUNNER_TEMP", "").strip()
    if runner_temp:
        return Path(runner_temp) / "markturbo-tools" / "bin"
    return Path.home() / ".local" / "bin"


def download_archive(url: str, dest: Path, timeout: float = 120.0) -> None:
    request = urllib.request.Request(
        url, headers={"User-Agent": f"markturbo-gitleaks-installer/{GITLEAKS_VERSION}"}
    )
    with urllib.request.urlopen(request, timeout=timeout) as response, dest.open("wb") as out:
        shutil.copyfileobj(response, out)


def register_github_path(bin_dir: Path, github_path_env: str | None = None) -> bool:
    github_path = (
        github_path_env if github_path_env is not None else os.environ.get("GITHUB_PATH", "")
    ).strip()
    if not github_path:
        return False
    with Path(github_path).open("a", encoding="utf-8", newline="\n") as handle:
        handle.write(f"{bin_dir}\n")
    return True


def install(
    dest_dir: Path | None = None,
    *,
    system_name: str | None = None,
    machine_name: str | None = None,
    write_github_path: bool = True,
) -> Path:
    asset = asset_for_target(system_name, machine_name)
    target_dir = (dest_dir or default_install_dir()).resolve()
    target_bin = target_dir / asset.binary_name

    with tempfile.TemporaryDirectory(prefix="markturbo-gitleaks-install-") as tmpdir:
        archive_path = Path(tmpdir) / asset.filename
        url = f"{RELEASE_BASE_URL}/{asset.filename}"
        download_archive(url, archive_path)
        verify_sha256(archive_path, asset.sha256)
        installed = extract_binary(archive_path, asset, target_dir)

    if write_github_path:
        register_github_path(target_dir)
    return installed


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=f"Install pinned gitleaks v{GITLEAKS_VERSION} with SHA-256 verification."
    )
    parser.add_argument(
        "--dest",
        type=Path,
        default=None,
        help="directory for the extracted gitleaks binary (default: $RUNNER_TEMP/markturbo-tools/bin or ~/.local/bin)",
    )
    parser.add_argument(
        "--no-github-path",
        action="store_true",
        help="do not append the install directory to GITHUB_PATH",
    )
    args = parser.parse_args(argv)
    installed = install(args.dest, write_github_path=not args.no_github_path)
    print(f"installed gitleaks v{GITLEAKS_VERSION} to {installed}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
