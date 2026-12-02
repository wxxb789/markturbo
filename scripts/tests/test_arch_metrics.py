"""Tests for the Goal 23 size and coupling measures."""

from __future__ import annotations

import json
import tempfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from unittest import mock

from scripts.markturbo_tools import arch_metrics, cli


def write(root: Path, relative: str, text: str) -> Path:
    path = root / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")
    return path


_CFG_PREDICATE_CASES = (
    ("#[cfg(test)]", frozenset(), True),
    ("#[cfg(all(test, windows))]", frozenset(), True),
    ("#[cfg(any(test, windows))]", frozenset(), False),
    ('#[cfg(any(test, feature = "test-vault"))]', frozenset(), False),
    ('#[cfg(any(test, feature = "test-vault"))]', frozenset({"test-vault"}), True),
    ('#[cfg(feature = "test-vault")]', frozenset({"test-vault"}), True),
    ('#[cfg(feature = "shipped")]', frozenset({"test-vault"}), False),
    ("#[cfg(not(test))]", frozenset(), False),
    ("#[cfg(all(not(test), unix))]", frozenset(), False),
)


class CfgPredicateTests(unittest.TestCase):
    def test_items_are_test_only_exactly_where_their_predicate_cannot_be_true(self) -> None:
        for predicate, features, test_only in _CFG_PREDICATE_CASES:
            with self.subTest(predicate=predicate, features=sorted(features)):
                with tempfile.TemporaryDirectory() as temporary:
                    source = write(
                        Path(temporary),
                        "crates/mt-app/src/state/slice.rs",
                        f"{predicate}\n"
                        "fn fixture() {\n"
                        "    row();\n"
                        "}\n"
                        "pub fn kept() {}\n",
                    )

                    self.assertEqual(
                        arch_metrics.production_lines(source, features),
                        1 if test_only else 5,
                    )

    def test_module_files_are_test_only_exactly_where_their_predicate_cannot_be_true(
        self,
    ) -> None:
        for predicate, features, test_only in _CFG_PREDICATE_CASES:
            with self.subTest(predicate=predicate, features=sorted(features)):
                with tempfile.TemporaryDirectory() as temporary:
                    root = Path(temporary)
                    write(root, "crates/mt-app/src/state.rs", f"{predicate}\nmod owned;\n")
                    write(root, "crates/mt-app/src/state/owned.rs", "fn row() {}\n")

                    self.assertEqual(
                        arch_metrics.excluded_sources(
                            root, arch_metrics.rust_sources(root), features
                        ),
                        {"crates/mt-app/src/state/owned.rs"} if test_only else set(),
                    )


class ProductionLineTests(unittest.TestCase):
    def test_cfg_gated_items_are_not_production_lines(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            source = write(
                Path(temporary),
                "crates/mt-app/src/state/slice.rs",
                "pub fn kept() {}\n"
                "#[cfg(test)]\n"
                "mod tests {\n"
                "    fn one() {}\n"
                "}\n"
                '#[cfg(all(test, feature = "test-vault"))]\n'
                "fn fixture() {\n"
                "    row();\n"
                "}\n"
                "pub fn tail() {}\n",
            )

            self.assertEqual(arch_metrics.production_lines(source, frozenset()), 2)

    def test_cfg_gated_items_are_not_production_lines_at_every_depth(self) -> None:
        cases = {
            "impl method": (
                "pub fn kept() {}\n"
                "impl S {\n"
                "    #[cfg(test)]\n"
                "    fn fixture() {\n"
                "        row();\n"
                "    }\n"
                "}\n",
                3,
            ),
            "impl const": (
                "pub fn kept() {}\n"
                "impl S {\n"
                "    #[cfg(test)]\n"
                "    const FIXTURE: usize = 1;\n"
                "}\n",
                3,
            ),
            "trait impl associated type": (
                "pub fn kept() {}\n"
                "impl T for S {\n"
                "    #[cfg(test)]\n"
                "    type Fixture = usize;\n"
                "}\n",
                3,
            ),
            "function body item": (
                "pub fn kept() {\n"
                "    #[cfg(test)]\n"
                "    fn fixture() {\n"
                "        row();\n"
                "    }\n"
                "    tail();\n"
                "}\n",
                3,
            ),
            "impl item inside a function body": (
                "pub fn kept() {\n"
                "    struct S;\n"
                "    impl S {\n"
                "        #[cfg(test)]\n"
                "        fn fixture() {}\n"
                "    }\n"
                "}\n",
                5,
            ),
            "function body macro_rules": (
                "pub fn kept() {\n"
                "    #[cfg(test)]\n"
                "    macro_rules! fixture {\n"
                "        () => {\n"
                "            fn row() {}\n"
                "        };\n"
                "    }\n"
                "    tail();\n"
                "}\n",
                3,
            ),
            "module macro_rules": (
                "pub fn kept() {}\n"
                "#[cfg(test)]\n"
                "macro_rules! fixture {\n"
                "    () => {\n"
                "        fn row() {}\n"
                "    };\n"
                "}\n",
                1,
            ),
            "function body statement": (
                "pub fn kept() {\n"
                "    #[cfg(test)]\n"
                "    let fixture = 1;\n"
                "    tail();\n"
                "}\n",
                3,
            ),
        }
        for label, (text, expected) in cases.items():
            with self.subTest(position=label):
                with tempfile.TemporaryDirectory() as temporary:
                    source = write(Path(temporary), "crates/mt-app/src/state/slice.rs", text)

                    self.assertEqual(
                        arch_metrics.production_lines(source, frozenset()), expected
                    )

    def test_cfg_predicates_without_test_stay_production_lines(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            source = write(
                Path(temporary),
                "crates/mt-app/src/state/slice.rs",
                '#[cfg(any(feature = "x"))]\n'
                "fn gated() {\n"
                "    row();\n"
                "}\n",
            )

            self.assertEqual(arch_metrics.production_lines(source, frozenset()), 4)


class TestFeatureSetTests(unittest.TestCase):
    def test_only_unreachable_test_prefixed_features_are_test_only(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(
                root,
                "crates/mt-app/Cargo.toml",
                "[package]\n"
                'name = "mt-app"\n'
                "[features]\n"
                'default = ["shipped"]\n'
                'shipped = ["dep:genai", "test-indirect", "mt-core/test-cross"]\n'
                'test-vault = ["mt-core/test-support"]\n'
                "test-indirect = []\n"
                "extra = []\n",
            )
            write(
                root,
                "crates/mt-core/Cargo.toml",
                "[package]\n"
                'name = "mt-core"\n'
                "[features]\n"
                "default = []\n"
                "test-support = []\n"
                "test-cross = []\n",
            )

            self.assertEqual(
                arch_metrics.derived_test_only_features(root),
                frozenset({"test-support", "test-vault"}),
            )

    def test_a_test_only_feature_gates_its_mod_out_of_production(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(
                root,
                "crates/mt-app/Cargo.toml",
                '[package]\nname = "mt-app"\n[features]\ntest-vault = []\n',
            )
            write(
                root,
                "crates/mt-core/Cargo.toml",
                '[package]\nname = "mt-core"\n[features]\ndefault = []\n',
            )
            source = write(
                root,
                "crates/mt-app/src/lib.rs",
                '#[cfg(any(test, feature = "test-vault"))]\n'
                "pub mod test_env;\n"
                "pub fn kept() {}\n",
            )
            write(root, "crates/mt-app/src/test_env.rs", "pub fn fixture() {}\n")
            features = arch_metrics.derived_test_only_features(root)

            self.assertEqual(features, frozenset({"test-vault"}))
            self.assertEqual(arch_metrics.production_lines(source, features), 1)
            self.assertEqual(
                arch_metrics.excluded_sources(
                    root, arch_metrics.rust_sources(root), features
                ),
                {"crates/mt-app/src/test_env.rs"},
            )


class ExcludedSourceTests(unittest.TestCase):
    def test_test_gated_mod_files_and_their_children_are_excluded(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(root, "crates/mt-app/src/state.rs", "mod slice;\n#[cfg(test)]\nmod tests;\n")
            write(root, "crates/mt-app/src/state/tests/mod.rs", "mod row;\n")
            write(root, "crates/mt-app/src/state/tests/row.rs", "fn helper() {}\n")
            write(root, "crates/mt-app/src/state/slice.rs", "pub fn kept() {}\n")
            write(
                root,
                "crates/mt-app/src/lib.rs",
                '#[cfg(all(test, feature = "test-vault"))]\nmod test_vault;\n',
            )
            write(root, "crates/mt-app/src/test_vault.rs", "pub fn fixture() {}\n")

            self.assertEqual(
                arch_metrics.excluded_sources(root, arch_metrics.rust_sources(root), frozenset()),
                {
                    "crates/mt-app/src/state/tests/mod.rs",
                    "crates/mt-app/src/state/tests/row.rs",
                    "crates/mt-app/src/test_vault.rs",
                },
            )


class OversizedFileTests(unittest.TestCase):
    def test_only_files_over_the_limit_are_listed(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            limit = arch_metrics.OVERSIZED_PRODUCTION_LINES
            write(root, "crates/mt-app/src/state.rs", "pub fn kept() {}\n")
            write(root, "crates/mt-app/src/state/big.rs", "fn row() {}\n" * (limit + 1))
            write(root, "crates/mt-app/src/state/exact.rs", "fn row() {}\n" * limit)
            write(root, "crates/mt-app/src/ui/small.rs", "fn row() {}\n" * (limit - 1))
            write(root, "crates/mt-app/src/ui/test_support.rs", "fn row() {}\n" * (limit + 1))

            result = arch_metrics.metrics(root)
            total = result["total_production_rust_lines"]

            self.assertEqual(
                result["oversized_files"],
                [{"path": "crates/mt-app/src/state/big.rs", "production_lines": limit + 1}],
            )
            assert isinstance(total, int)
            self.assertGreater(total, limit)


class StateToUiReferenceTests(unittest.TestCase):
    def test_motion_paths_are_allowed_and_other_ui_paths_are_reported(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(root, "crates/mt-app/src/state.rs", "pub fn kept() {}\n")
            write(
                root,
                "crates/mt-app/src/state/view.rs",
                "use crate::ui::motion::TIMER;\n"
                "use crate::ui::widgets::Widget;\n"
                "fn open() {\n"
                "    let _ = crate::ui::shell::show();\n"
                "}\n",
            )

            result = arch_metrics.metrics(root)

            self.assertEqual(
                result["state_to_ui_refs"],
                [
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 2,
                        "path": "crate::ui::widgets::Widget",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 4,
                        "path": "crate::ui::shell::show",
                    },
                ],
            )

    def test_grouped_glob_and_relative_imports_resolve_against_the_importing_module(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(root, "crates/mt-app/src/state.rs", "pub fn kept() {}\n")
            write(
                root,
                "crates/mt-app/src/state/view.rs",
                "use crate::{ui::shell};\n"
                "use crate::{a, ui::{x, y}};\n"
                "use crate::ui::*;\n"
                "use crate::{ui::{self, motion::X}};\n"
                "use super::super::ui::above;\n"
                "use super::ui::own;\n"
                "use ui::bare;\n"
                "use crate::ui::alias::U as U2;\n"
                "use crate::ui;\n"
                "fn open() {\n"
                "    crate::ui::shell::show();\n"
                "}\n",
            )

            self.assertEqual(
                arch_metrics.metrics(root)["state_to_ui_refs"],
                [
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 1,
                        "path": "crate::ui::shell",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 2,
                        "path": "crate::ui::x",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 2,
                        "path": "crate::ui::y",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 3,
                        "path": "crate::ui::*",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 4,
                        "path": "crate::ui",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 5,
                        "path": "crate::ui::above",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 8,
                        "path": "crate::ui::alias::U",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 9,
                        "path": "crate::ui",
                    },
                    {
                        "file": "crates/mt-app/src/state/view.rs",
                        "line": 11,
                        "path": "crate::ui::shell::show",
                    },
                ],
            )

    def test_the_importing_module_decides_what_self_and_super_name(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(
                root,
                "crates/mt-app/src/state.rs",
                "use super::ui::shell;\n"
                "use self::ui::inner;\n"
                "pub fn kept() {}\n",
            )
            write(
                root,
                "crates/mt-app/src/state/nested/mod.rs",
                "use super::super::ui::deep;\n"
                "use super::ui::sibling;\n"
                "pub fn kept() {}\n",
            )

            self.assertEqual(
                arch_metrics.metrics(root)["state_to_ui_refs"],
                [
                    {
                        "file": "crates/mt-app/src/state.rs",
                        "line": 1,
                        "path": "crate::ui::shell",
                    },
                    {
                        "file": "crates/mt-app/src/state/nested/mod.rs",
                        "line": 1,
                        "path": "crate::ui::deep",
                    },
                ],
            )

    def test_relative_imports_resolve_against_the_inline_module_that_holds_them(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            write(
                root,
                "crates/mt-app/src/state.rs",
                "mod nested {\n"
                "    use super::super::ui::shell;\n"
                "    use super::ui as own;\n"
                "}\n"
                "mod ui {}\n"
                "pub fn kept() {}\n",
            )

            self.assertEqual(
                arch_metrics.metrics(root)["state_to_ui_refs"],
                [
                    {
                        "file": "crates/mt-app/src/state.rs",
                        "line": 2,
                        "path": "crate::ui::shell",
                    },
                ],
            )


class EntryPointTests(unittest.TestCase):
    def test_main_prints_json_and_fails_only_while_a_measure_is_exceeded(self) -> None:
        passing = {
            "oversized_files": [],
            "state_to_ui_refs": [],
            "test_only_features": [],
            "total_production_rust_lines": 1,
        }
        output = StringIO()
        with (
            mock.patch.object(arch_metrics, "metrics", return_value=passing),
            redirect_stdout(output),
        ):
            self.assertEqual(arch_metrics.main(), 0)
        self.assertEqual(json.loads(output.getvalue()), passing)

        failing = {
            "oversized_files": [{"path": "crates/mt-app/src/ui/big.rs", "production_lines": 1501}],
            "state_to_ui_refs": [],
            "test_only_features": [],
            "total_production_rust_lines": 1,
        }
        with (
            mock.patch.object(arch_metrics, "metrics", return_value=failing),
            redirect_stdout(StringIO()),
        ):
            self.assertEqual(arch_metrics.main(), 1)

    def test_the_cli_exposes_the_arch_metrics_subcommand(self) -> None:
        self.assertEqual(
            cli.UTILITY_COMMANDS["arch-metrics"], "scripts.markturbo_tools.arch_metrics"
        )
        self.assertEqual(cli.parser().parse_args(["arch-metrics"]).command, "arch-metrics")


if __name__ == "__main__":
    unittest.main()
