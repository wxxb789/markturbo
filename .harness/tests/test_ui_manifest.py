"""The patched crates must also reach the workspace nsh generates for the UI."""

from __future__ import annotations

import re
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
APP = ROOT / "crates" / "mt-app"


def patches(manifest: Path) -> dict[str, Path]:
    table = tomllib.loads(manifest.read_text(encoding="utf-8"))["patch"]["crates-io"]
    return {name: (manifest.parent / spec["path"]).resolve() for name, spec in table.items()}


def token(name: str) -> float:
    source = (APP / "src" / "ui" / "tokens.rs").read_text(encoding="utf-8")
    return float(re.search(rf"pub const {name}: f32 = ([0-9.]+);", source)[1])


class UiManifestTests(unittest.TestCase):
    def test_both_roots_open_the_same_window(self) -> None:
        tsx = (APP / "App.tsx").read_text(encoding="utf-8")
        rust = (APP / "src" / "app.rs").read_text(encoding="utf-8")
        size = re.search(r"default_size\(size\(px\(([0-9.]+)\), px\(([0-9.]+)\)\)\)", rust)

        def numbers(pattern: str) -> list[float]:
            return [float(value) for value in re.search(pattern, tsx).groups()]

        self.assertEqual(
            numbers(r"defaultSize=\{\{ width: (\d+), height: (\d+) \}\}"),
            [float(size[1]), float(size[2])],
        )
        self.assertEqual(
            numbers(r"minSize=\{\{ width: (\d+), height: (\d+) \}\}"),
            [token("WINDOW_MIN_W"), token("WINDOW_MIN_H")],
        )
        self.assertEqual(
            numbers(r'titleBar=\{\{ style: "hidden", height: (\d+) \}\}'),
            [token("TITLE_ROW_H")],
        )

    def test_the_app_manifest_repeats_every_root_patch(self) -> None:
        # nsh reads `[patch]` only from the manifest beside `nsh.json`, so the
        # vendored RaTeX clamp is lost there unless it is repeated.
        self.assertEqual(patches(APP / "Cargo.toml"), patches(ROOT / "Cargo.toml"))

    def test_the_lock_takes_ratex_parser_from_vendor(self) -> None:
        packages = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
        parsers = [package for package in packages if package["name"] == "ratex-parser"]

        self.assertEqual(len(parsers), 1)
        self.assertNotIn("source", parsers[0])
