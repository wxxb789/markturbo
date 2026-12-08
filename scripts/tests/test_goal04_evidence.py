"""Synthetic contract tests for Goal 04 build, startup, first-use, and decision evidence."""

from __future__ import annotations

import argparse
import copy
import hashlib
import json
import tempfile
import unittest
from contextlib import chdir
from datetime import UTC, datetime
from pathlib import Path
from unittest import mock

from scripts.markturbo_tools import goal04, metrics, probe

from .probe_fixtures import (
    build_manifest,
    fingerprint_mock,
    fixture_build_evidence,
    fixture_fingerprint,
    fixture_host_context,
    fixture_model_first_use_evidence,
    fixture_model_transport_decision_evidence,
    fixture_source_state,
    fixture_startup_evidence,
    fixture_threshold_evidence,
    goal04_contract,
)


class Goal04BuildEvidenceTests(unittest.TestCase):
    @staticmethod
    def load(
        manifest: Path,
        *,
        variant_name: str,
        source: dict[str, object],
        executable: Path,
        evidence: dict[str, object],
        actual_executable: dict[str, object] | None = None,
    ) -> dict[str, object]:
        from scripts.markturbo_tools.native import runtime as native_runtime

        def sha256_file(path: Path) -> mock.Mock:
            if Path(path).name == "Cargo.lock":
                return fingerprint_mock(evidence["cargo_lock"])
            if Path(path) == executable:
                return fingerprint_mock(actual_executable or evidence["executable"])
            raise AssertionError(path)

        with (
            goal04_contract(),
            mock.patch.object(native_runtime, "sha256_file", side_effect=sha256_file),
        ):
            return probe.load_build_evidence(
                manifest,
                variant_name=variant_name,
                source=source,
                executable=executable,
            )

    def test_validate_build_evidence_rejects_feature_mismatch(self) -> None:
        evidence = fixture_build_evidence("no-model")
        evidence["features"]["default_features"] = True

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "feature set"):
                probe.validate_build_evidence(evidence)

    def test_validate_build_evidence_requires_no_model_behavior_verification(
        self,
    ) -> None:
        evidence = fixture_build_evidence("no-model")
        evidence["behavior_verification"] = None

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "behavior verification"):
                probe.validate_build_evidence(evidence)

    def test_cargo_config_context_records_only_content_free_fingerprints(self) -> None:
        data = b'[target.x86_64-pc-windows-msvc]\nlinker = "C:/secret/tool.exe"\n'
        # A relative workspace stops the ancestor walk at the temporary cwd.
        with (
            tempfile.TemporaryDirectory() as directory,
            chdir(directory),
            mock.patch.object(goal04, "REPO", Path("workspace")),
        ):
            cargo_home = Path(directory)
            config = cargo_home / "config.toml"
            config.write_bytes(data)
            context = goal04.goal04_cargo_config_context({"CARGO_HOME": directory})

        self.assertEqual(
            context,
            {
                "cargo_home_overridden": True,
                "files": [
                    {
                        "scope": "cargo-home",
                        "name": "config.toml",
                        "byte_count": len(data),
                        "sha256": hashlib.sha256(data).hexdigest(),
                    }
                ],
            },
        )
        serialized = json.dumps(context)
        self.assertNotIn("secret", serialized)
        for path in (directory, cargo_home.as_posix()):
            self.assertNotIn(json.dumps(path)[1:-1], serialized)

    def test_cargo_config_context_records_ancestor_fingerprint(self) -> None:
        data = b'[build]\ntarget-dir = "private-target"\n'
        with (
            tempfile.TemporaryDirectory() as directory,
            chdir(directory),
            mock.patch.object(goal04, "REPO", Path("outer/workspace")),
        ):
            goal04.REPO.mkdir(parents=True)
            config = Path("outer/.cargo/config.toml")
            config.parent.mkdir()
            config.write_bytes(data)
            decoy = Path("unrelated/.cargo/config.toml")
            decoy.parent.mkdir(parents=True)
            decoy.write_bytes(b'[build]\ntarget-dir = "decoy-target"\n')
            context = goal04.goal04_cargo_config_context(
                {"CARGO_HOME": str(Path(directory) / "cargo-home")}
            )

        self.assertEqual(
            context,
            {
                "cargo_home_overridden": True,
                "files": [
                    {
                        "scope": "ancestor-1",
                        "name": "config.toml",
                        "byte_count": len(data),
                        "sha256": hashlib.sha256(data).hexdigest(),
                    }
                ],
            },
        )

    def test_toolchain_parsers_reject_unknown_output_lines(self) -> None:
        cargo_output = "\n".join(
            [
                "cargo 1.98.0 (797e8a9bc 2026-08-05)",
                "release: 1.98.0",
                f"commit-hash: {'7' * 40}",
                "commit-date: 2026-08-05",
                f"host: {probe.GOAL04_TARGET}",
                "libgit2: 1.9.4 (sys:0.21.0 vendored)",
                "libcurl: 8.21.0-DEV (sys:0.4.90+curl-8.21.0 vendored ssl:Schannel)",
                "os: Windows 10.0.26200 (Windows 11 Enterprise) [64-bit]",
            ]
        )
        cargo_output = cargo_output.replace("7" * 9, "797e8a9bc", 1)
        parsed = goal04.parse_goal04_cargo_version(cargo_output)
        self.assertEqual(parsed["release"], "1.98.0")

        with self.assertRaisesRegex(ValueError, "Cargo version output"):
            goal04.parse_goal04_cargo_version(
                cargo_output + "\nOPENAI_API_KEY=private-token\n"
            )

    def test_build_environment_removes_toolchain_and_target_overrides(self) -> None:
        overrides = {
            "CARGO_BUILD_RUSTC": "private-rustc",
            "CARGO_BUILD_RUSTC_WRAPPER": "private-wrapper",
            "CARGO_BUILD_RUSTFLAGS": "private-flags",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER": "private-linker",
            "CARGO_PROFILE_RELEASE_OPT_LEVEL": "0",
            "RUSTC": "private-rustc",
            "RUSTFLAGS": "private-flags",
            "RUSTUP_TOOLCHAIN": "private-toolchain",
            "CARGO_HOME": "C:/cargo-home",
        }
        with mock.patch.dict(goal04.os.environ, overrides, clear=True):
            env = goal04.goal04_build_environment(Path("target-dir"), "opt-s")

        for name in overrides:
            if name not in {"CARGO_HOME", "CARGO_PROFILE_RELEASE_OPT_LEVEL"}:
                self.assertNotIn(name, env)
        self.assertEqual(env["CARGO_HOME"], "C:/cargo-home")
        self.assertEqual(env["CARGO_INCREMENTAL"], "0")
        self.assertEqual(env["CARGO_PROFILE_RELEASE_OPT_LEVEL"], "s")

    def test_dependency_graph_parser_ignores_cargo_dedupe_markers(self) -> None:
        packages, features = probe.parse_goal04_dependency_graph(
            "reqwest v0.13.4|__rustls,http2\n"
            "tokio v1.53.1|net,rt-multi-thread,time (*)\n"
            "tokio v1.53.1|net,rt-multi-thread,time\n"
        )

        self.assertEqual(packages, ["reqwest", "tokio"])
        self.assertEqual(features["reqwest"], ["__rustls", "http2"])
        self.assertEqual(features["tokio"], ["net", "rt-multi-thread", "time"])

    def test_bloat_normalization_redacts_non_crate_msvc_attribution_labels(
        self,
    ) -> None:
        crates = probe.normalize_goal04_bloat_crates(
            [
                {"name": "genai", "size": 6000},
                {"name": "", "size": 582291},
                {"name": "enum2$<gpui_component", "size": 98244},
                {"name": "sk-proj-private-token", "size": 30},
                {"name": "genai?", "size": 20},
                {"name": "gpui_component", "size": 100},
            ],
            {"genai", "gpui-component"},
        )

        self.assertIn({"name": "[Unknown]", "size": 582291}, crates)
        self.assertIn({"name": "[Other MSVC attribution]", "size": 98274}, crates)
        self.assertIn({"name": "genai?", "size": 20}, crates)
        self.assertIn({"name": "gpui-component", "size": 100}, crates)
        self.assertNotIn("enum2$<gpui_component", repr(crates))
        self.assertNotIn("private-token", repr(crates))

        no_model = probe.normalize_goal04_bloat_crates(
            [{"name": "genai?", "size": 20}], {"gpui", "mt_app"}
        )
        self.assertEqual(
            no_model, [{"name": "[Other MSVC attribution]", "size": 20}]
        )

    def test_validate_bloat_accepts_only_normalized_attribution_labels(self) -> None:
        evidence = fixture_build_evidence("full")
        evidence["cargo_bloat"]["crates"].extend(
            [
                {"name": "[Unknown]", "size": 582291},
                {"name": "[Other MSVC attribution]", "size": 98274},
            ]
        )

        with goal04_contract():
            probe.validate_build_evidence(evidence)

            evidence["cargo_bloat"]["crates"][-1]["name"] = "sk-proj-private-token"
            with self.assertRaisesRegex(ValueError, "invalid cargo-bloat crate record"):
                probe.validate_build_evidence(evidence)

    def test_load_build_evidence_accepts_canonical_manifest(self) -> None:
        with build_manifest(301) as (source, canonical, manifest, executable):
            loaded = self.load(
                manifest,
                variant_name="full",
                source=source,
                executable=executable,
                evidence=canonical,
            )

        self.assertEqual(loaded, canonical)

    def test_load_build_evidence_rejects_variant_source_and_hash_mismatch(self) -> None:
        with build_manifest(302) as (source, canonical, manifest, executable):
            with self.assertRaisesRegex(ValueError, "variant does not match its label"):
                self.load(
                    manifest,
                    variant_name="no-model",
                    source=source,
                    executable=executable,
                    evidence=canonical,
                )
            with self.assertRaisesRegex(ValueError, "different source state"):
                self.load(
                    manifest,
                    variant_name="full",
                    source=fixture_source_state(dirty=True),
                    executable=executable,
                    evidence=canonical,
                )
            with self.assertRaisesRegex(
                ValueError, "executable fingerprint does not match"
            ):
                self.load(
                    manifest,
                    variant_name="full",
                    source=source,
                    executable=executable,
                    evidence=canonical,
                    actual_executable=fixture_fingerprint(999),
                )


class StartupEvidenceContractTests(unittest.TestCase):
    def test_validate_startup_evidence_rejects_warm_mode_without_warmup(self) -> None:
        evidence = fixture_startup_evidence(("full", "no-model"), cache_state="warm")
        evidence["warmup_launches_per_variant"] = 0

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "measurement controls"):
                probe.validate_startup_evidence(evidence)

    def test_validate_startup_evidence_rejects_non_string_cache_state(self) -> None:
        evidence = fixture_startup_evidence(("full", "no-model"), cache_state="warm")
        evidence["cache_state"] = []

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "cache contract"):
                probe.validate_startup_evidence(evidence)

    def test_validate_startup_evidence_rejects_no_model_alias_pair(self) -> None:
        evidence = fixture_startup_evidence(("opt-3", "no-model"))

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "full/no-model decision pair"):
                probe.validate_startup_evidence(evidence)

    def test_validate_startup_evidence_requires_matching_toolchains(self) -> None:
        evidence = fixture_startup_evidence(("full", "no-model"))
        evidence["variants"][1]["build"]["toolchain"]["rustc"]["release"] = "1.91.0"

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "different Rust toolchains"):
                probe.validate_startup_evidence(evidence)

    def test_validate_startup_evidence_rejects_unknown_label(self) -> None:
        evidence = fixture_startup_evidence(("bare",))
        evidence["variants"][0]["label"] = "mystery"
        evidence["preflight"] = {"mystery": evidence["preflight"]["bare"]}

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "distinct variant labels"):
                probe.validate_startup_evidence(evidence)

    def test_validate_startup_evidence_rejects_bad_digest_and_negative_bytes(
        self,
    ) -> None:
        with goal04_contract():
            for label, mutator in [
                (
                    "negative bytes",
                    lambda evidence: evidence["threshold"]["artifact"].update(
                        byte_count=-1
                    ),
                ),
                (
                    "bad digest",
                    lambda evidence: evidence["threshold"]["artifact"].update(
                        sha256="not-a-digest"
                    ),
                ),
            ]:
                with self.subTest(label=label):
                    evidence = fixture_startup_evidence(("full", "no-model"))
                    mutator(evidence)
                    with self.assertRaisesRegex(
                        ValueError, "invalid threshold artifact fingerprint"
                    ):
                        probe.validate_startup_evidence(evidence)

    def test_validate_startup_evidence_rejects_invalid_sample_shape_or_order(
        self,
    ) -> None:
        with goal04_contract():
            evidence = fixture_startup_evidence(("bare",))
            invalid_shape = copy.deepcopy(evidence)
            invalid_shape["variants"][0]["samples"][0].pop("threads")
            with self.assertRaisesRegex(ValueError, "invalid sample shape"):
                probe.validate_startup_evidence(invalid_shape)

            invalid_order = copy.deepcopy(evidence)
            invalid_order["variants"][0]["samples"][0]["first_frame_painted_ms"] = 12.5
            with self.assertRaisesRegex(ValueError, "milestone order"):
                probe.validate_startup_evidence(invalid_order)

    def test_validate_startup_evidence_rejects_forged_summary_or_comparison(
        self,
    ) -> None:
        with goal04_contract():
            evidence = fixture_startup_evidence(("bare", "opt-s"))
            forged_summary = copy.deepcopy(evidence)
            forged_summary["variants"][0]["summary"] = {
                "process_created_ms": {"median": 0.0, "p95": 0.0}
            }
            with self.assertRaisesRegex(ValueError, "summary does not match"):
                probe.validate_startup_evidence(forged_summary)

            forged_comparison = copy.deepcopy(evidence)
            forged_comparison["comparison"] = {}
            with self.assertRaisesRegex(ValueError, "comparison does not match"):
                probe.validate_startup_evidence(forged_comparison)


class ThresholdEvidenceTests(unittest.TestCase):
    def test_validate_threshold_evidence_rejects_unapproved(self) -> None:
        evidence = fixture_threshold_evidence(status="PENDING")
        with self.assertRaisesRegex(ValueError, "not owner-approved"):
            probe.validate_threshold_evidence(evidence)

    def test_load_threshold_evidence_rejects_post_measure_and_source_mismatch(
        self,
    ) -> None:
        from scripts.markturbo_tools.native import runtime as native_runtime

        source = fixture_source_state()
        canonical = probe.canonical_threshold_evidence(
            fixture_threshold_evidence(source=source)
        )

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "threshold.json"
            path.write_text(json.dumps(canonical), encoding="utf-8")

            with mock.patch.object(
                native_runtime,
                "sha256_file",
                return_value=fingerprint_mock(fixture_fingerprint(701)),
            ):
                with self.assertRaisesRegex(ValueError, "different source state"):
                    probe.load_threshold_evidence(
                        path,
                        source=fixture_source_state(dirty=True),
                        checked_at=datetime(2026, 9, 2, 12, 0, tzinfo=UTC),
                    )
                with self.assertRaisesRegex(
                    ValueError, "created after measurement began"
                ):
                    probe.load_threshold_evidence(
                        path,
                        source=source,
                        checked_at=datetime(2026, 9, 2, 11, 49, tzinfo=UTC),
                    )


class ModelFirstUseEvidenceTests(unittest.TestCase):
    def test_command_rejects_toolchain_mismatch_before_measurement(self) -> None:
        source = fixture_source_state()
        test_build = fixture_build_evidence("model-first-use", source=source)
        full_build = fixture_build_evidence("full", source=source)
        test_build["toolchain"]["cargo"]["release"] = "1.91.0"

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            executable = root / "model-first-use.exe"
            app_executable = root / "markturbo.exe"
            executable.write_bytes(b"test")
            app_executable.write_bytes(b"app")
            args = argparse.Namespace(
                rounds=10,
                warmup=0,
                timeout=30.0,
                exe=executable,
                evidence=root / "model-first-use.json",
                quiet_evidence=root / "quiet.json",
                build_evidence=root / "model-first-use-build.json",
                app_exe=app_executable,
                app_build_evidence=root / "full-build.json",
            )
            with (
                mock.patch.object(probe, "source_state", return_value=source),
                mock.patch.object(
                    probe, "goal04_host_context", return_value=fixture_host_context()
                ),
                mock.patch.object(probe, "read_evidence_object", return_value={}),
                mock.patch.object(probe, "validate_startup_quiet_evidence"),
                mock.patch.object(probe, "normalized_quiet_evidence", return_value={}),
                mock.patch.object(
                    probe,
                    "load_build_evidence",
                    side_effect=[test_build, full_build],
                ),
                mock.patch.object(probe, "model_first_use_once") as measure,
            ):
                with self.assertRaisesRegex(SystemExit, "different Rust toolchains"):
                    probe.cmd_model_first_use(args)

            measure.assert_not_called()

    def test_validate_model_first_use_evidence_requires_matching_toolchains(
        self,
    ) -> None:
        evidence = fixture_model_first_use_evidence()
        evidence["test_build"]["toolchain"]["cargo"]["release"] = "1.91.0"

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "build provenance is invalid"):
                probe.validate_model_first_use_evidence(evidence)

    def test_validate_model_first_use_evidence_rejects_wrong_build_role(self) -> None:
        evidence = fixture_model_first_use_evidence()
        evidence["test_build"] = fixture_build_evidence(
            "full",
            source=evidence["source"],
            executable=copy.deepcopy(evidence["executable"]),
        )

        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "build provenance is invalid"):
                probe.validate_model_first_use_evidence(evidence)

    def test_validate_model_first_use_evidence_rejects_forged_samples(self) -> None:
        with goal04_contract():
            evidence = fixture_model_first_use_evidence()
            invalid_summary = copy.deepcopy(evidence)
            invalid_summary["summary"] = {"median_us": 0.0, "p95_us": 0.0}
            with self.assertRaisesRegex(ValueError, "summary does not match"):
                probe.validate_model_first_use_evidence(invalid_summary)

            invalid_samples = copy.deepcopy(evidence)
            invalid_samples["samples_us"][0] = -1.0
            with self.assertRaisesRegex(ValueError, "samples are invalid"):
                probe.validate_model_first_use_evidence(invalid_samples)

            invalid_cache = copy.deepcopy(evidence)
            invalid_cache["cache_state"]["process"] = "reused process"
            with self.assertRaisesRegex(ValueError, "cache state"):
                probe.validate_model_first_use_evidence(invalid_cache)


class ModelTransportDecisionEvidenceTests(unittest.TestCase):
    def test_below_threshold_decision_is_bound_to_keep_in_process(self) -> None:
        evidence = fixture_model_transport_decision_evidence()
        with goal04_contract():
            probe.validate_model_transport_decision_evidence(evidence)

            invalid = copy.deepcopy(evidence)
            invalid["decision"] = "isolate in a worker"
            invalid["authorization"] = "model transport extraction authorized"
            with self.assertRaisesRegex(ValueError, "below-threshold"):
                probe.validate_model_transport_decision_evidence(invalid)

    def test_decision_requires_one_warm_and_one_fresh_profile_input(self) -> None:
        evidence = fixture_model_transport_decision_evidence()
        evidence["inputs"]["fresh_profile"]["cache_state"] = "warm"
        with goal04_contract():
            with self.assertRaisesRegex(ValueError, "input is invalid"):
                probe.validate_model_transport_decision_evidence(evidence)

    def test_decision_rejects_startup_evidence_from_an_old_source_state(self) -> None:
        warm = fixture_startup_evidence(("full", "no-model"), cache_state="warm")
        fresh = fixture_startup_evidence(
            ("full", "no-model"), cache_state="fresh-profile"
        )
        args = argparse.Namespace(
            owner_approved=True,
            evidence=Path("decision.json"),
            warm_evidence=Path("warm.json"),
            fresh_profile_evidence=Path("fresh.json"),
            decision="keep in-process",
        )

        with (
            mock.patch.object(
                goal04,
                "startup_decision_input",
                side_effect=[(warm, {}), (fresh, {})],
            ),
            mock.patch.object(
                goal04, "source_state", return_value=fixture_source_state(dirty=True)
            ),
        ):
            with self.assertRaisesRegex(SystemExit, "current source state"):
                probe.cmd_decide_goal04(args)


class PercentileTests(unittest.TestCase):
    def test_rejects_invalid_percentile_inputs(self) -> None:
        with self.assertRaisesRegex(ValueError, "zero samples"):
            metrics.nearest_rank_percentile([], 0.95)
        with self.assertRaisesRegex(ValueError, "range"):
            metrics.nearest_rank_percentile([1.0], 0.0)


if __name__ == "__main__":
    unittest.main()
