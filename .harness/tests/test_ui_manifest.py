"""The patched crates must also reach the workspace nsh generates for the UI."""

from __future__ import annotations

import json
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


def palette_of(source: str, name: str) -> dict[str, str]:
    """The `theme.json` colors of `tokens.rs`'s `name` palette."""
    alphas = {m[1]: int(m[2]) for m in re.finditer(r"const (A_\w+): u8 = (\d+);", source)}

    def parse(value: str) -> tuple[str, int]:
        found = re.fullmatch(r"hexa?\(0x([0-9A-Fa-f]{6})(?:, (\w+))?\)", value)
        return found[1].lower(), alphas[found[2]] if found[2] else 255

    def css(rgb: str, alpha: int) -> str:
        return f"#{rgb}" if alpha == 255 else f"#{rgb}{alpha:02x}"

    body = re.search(rf"pub const {name}: Palette = Palette \{{(.*?)\n\}};", source, re.DOTALL)[1]
    body = re.sub(r"^\s*//.*$", "", body, flags=re.MULTILINE)
    colors: dict[str, str] = {}
    parsed: dict[str, tuple[str, int]] = {}
    for field, value in re.findall(r"(\w+): (hexa?\([^)]*\)|\[[^\]]*\]),", body):
        key = field.replace("_", "-")
        if value.startswith("["):
            for index, item in enumerate(re.findall(r"hex\([^)]*\)", value)):
                colors[f"{key}-{index}"] = css(*parse(item))
        else:
            parsed[key] = parse(value)
            colors[key] = css(*parsed[key])

    def at(key: str, alpha: float) -> str:
        return css(parsed[key][0], int(alpha * 255 + 0.5))

    papers = re.search(r"if self\.is_dark \{\s*hex\(0x(\w+)\)\s*\} else \{\s*hex\(0x(\w+)\)", source)
    colors["shoji-paper"] = f"#{papers[1 if name == 'DARK' else 2].lower()}"
    colors["scrim"] = at("room", 0.70)
    for step in (6, 16, 24, 34):
        colors[f"ink-{step:02}"] = at("ink", step / 100)
    colors["ink-rest-45"] = at("ink-rest", 0.45)
    return colors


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

    def test_the_theme_carries_the_rust_palette(self) -> None:
        source = (APP / "src" / "ui" / "tokens.rs").read_text(encoding="utf-8")
        theme = json.loads((APP / "theme.json").read_text(encoding="utf-8"))["cssVars"]
        for mode, palette in (("dark", "DARK"), ("light", "LIGHT")):
            expected = palette_of(source, palette)
            self.assertGreater(len(expected), 30)
            self.assertEqual({name: theme[mode].get(name) for name in expected}, expected)

    def test_the_app_manifest_repeats_every_root_patch(self) -> None:
        # nsh reads `[patch]` only from the manifest beside `nsh.json`, so the
        # vendored RaTeX clamp is lost there unless it is repeated.
        self.assertEqual(patches(APP / "Cargo.toml"), patches(ROOT / "Cargo.toml"))

    def test_the_lock_takes_ratex_parser_from_vendor(self) -> None:
        packages = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))["package"]
        parsers = [package for package in packages if package["name"] == "ratex-parser"]

        self.assertEqual(len(parsers), 1)
        self.assertNotIn("source", parsers[0])
