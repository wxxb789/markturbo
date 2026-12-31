"""The patched crates must also reach the workspace nsh generates for the UI."""

from __future__ import annotations

import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "crates" / "mt-app"


def patches(manifest: Path) -> dict[str, Path]:
    table = tomllib.loads(manifest.read_text(encoding="utf-8"))["patch"]["crates-io"]
    return {name: (manifest.parent / spec["path"]).resolve() for name, spec in table.items()}


class UiManifestTests(unittest.TestCase):
    def test_the_app_manifest_repeats_every_root_patch(self) -> None:
        # nsh reads `[patch]` only from the manifest beside `nsh.json`, so the
        # vendored RaTeX clamp is lost there unless it is repeated.
        self.assertEqual(patches(APP / "Cargo.toml"), patches(ROOT / "Cargo.toml"))

    def test_the_lock_takes_ratex_parser_from_vendor(self) -> None:
        packages = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
        parsers = [package for package in packages if package["name"] == "ratex-parser"]

        self.assertEqual(len(parsers), 1)
        self.assertNotIn("source", parsers[0])
