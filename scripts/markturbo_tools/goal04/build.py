"""Goal 04 controlled-build commands, toolchain provenance, and build evidence."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from datetime import UTC, datetime
from pathlib import Path

from .common import (
    GOAL04_BUILD_VARIANTS,
    GOAL04_TARGET,
    MODEL_ATTRIBUTION_PACKAGES,
    SHA256_PATTERN,
    STARTUP_BUILD_SCHEMA,
    Goal04BuildVariant,
    is_exact_int,
    parse_evidence_time,
    read_evidence_object,
    repo_root,
    require_distinct_output_path,
    safe_metadata_text,
    validate_fingerprint,
    validate_pe_sections,
    validate_source_state,
)


def _goal04_pkg():
    return sys.modules[__package__ or "scripts.markturbo_tools.goal04"]


def _active_rust_target() -> str:
    return _goal04_pkg().rust_target()


def _active_source_state() -> dict[str, object]:
    return _goal04_pkg().source_state()


def goal04_build_command(variant: Goal04BuildVariant) -> list[str]:
    if variant.artifact_kind == "application":
        command = [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--target",
            GOAL04_TARGET,
            "-p",
            "mt-app",
            "--bin",
            variant.target_name,
        ]
    else:
        command = [
            "cargo",
            "test",
            "--release",
            "--locked",
            "--target",
            GOAL04_TARGET,
            "-p",
            "mt-core",
            "--test",
            variant.target_name,
            "--features",
            "model-transport",
            "--no-run",
            "--message-format=json-render-diagnostics",
        ]
    if variant.no_default_features:
        command.append("--no-default-features")
    return command


def goal04_behavior_verification_command(variant_name: str) -> list[str] | None:
    if variant_name != "no-model":
        return None
    return [
        "cargo",
        "test",
        "--release",
        "--locked",
        "--target",
        GOAL04_TARGET,
        "-p",
        "mt-core",
        "--lib",
        "--no-default-features",
        "translate::provider::ablation_tests::measurement_build_reports_the_removed_transport_after_preparation",
        "--",
        "--exact",
    ]


def goal04_bloat_command(variant: Goal04BuildVariant) -> list[str]:
    command = [
        "cargo",
        "bloat",
        "--release",
        "--locked",
        "--target",
        GOAL04_TARGET,
        "-p",
        "mt-app",
        "--bin",
        variant.target_name,
        "--crates",
        "-n",
        "0",
        "--message-format",
        "json",
    ]
    if variant.no_default_features:
        command.append("--no-default-features")
    return command


def goal04_tree_command(variant: Goal04BuildVariant) -> list[str]:
    command = [
        "cargo",
        "tree",
        "--locked",
        "--target",
        GOAL04_TARGET,
    ]
    if variant.artifact_kind == "test":
        command.extend(["-p", "mt-core", "--features", "model-transport"])
    else:
        command.extend(["-p", "mt-app"])
    command.extend(["--edges", "normal", "--prefix", "none", "--format", "{p}|{f}"])
    if variant.no_default_features:
        command.append("--no-default-features")
    return command


def goal04_cargo_config_context(env: dict[str, str]) -> dict[str, object]:
    root = repo_root()
    candidates: list[tuple[str, Path]] = []
    for index, parent in enumerate([root, *root.parents]):
        scope = "workspace" if index == 0 else f"ancestor-{index}"
        for name in ("config.toml", "config"):
            candidates.append((scope, parent / ".cargo" / name))
    cargo_home = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    for name in ("config.toml", "config"):
        candidates.append(("cargo-home", cargo_home / name))

    files: list[dict[str, object]] = []
    seen: set[Path] = set()
    for scope, path in candidates:
        try:
            resolved = path.resolve()
            if resolved in seen or not resolved.is_file():
                continue
            data = resolved.read_bytes()
        except OSError as error:
            raise ValueError("could not fingerprint Cargo configuration") from error
        seen.add(resolved)
        files.append(
            {
                "scope": scope,
                "name": path.name,
                "byte_count": len(data),
                "sha256": hashlib.sha256(data).hexdigest(),
            }
        )
    files.sort(key=lambda item: (str(item["scope"]), str(item["name"])))
    return {
        "cargo_home_overridden": "CARGO_HOME" in env,
        "files": files,
    }


def goal04_toolchain_context(cargo: str, env: dict[str, str]) -> dict[str, object]:
    cargo_path = Path(cargo)
    rustc_name = "rustc.exe" if sys.platform == "win32" else "rustc"
    rustc_path = cargo_path.with_name(rustc_name)
    if not rustc_path.is_file():
        discovered = shutil.which("rustc", path=env.get("PATH"))
        if discovered is None:
            raise ValueError("rustc not found")
        rustc_path = Path(discovered)

    def version_output(executable: Path, arguments: list[str]) -> str:
        try:
            result = subprocess.run(
                [str(executable), *arguments],
                cwd=repo_root(),
                env=env,
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
            )
        except OSError as error:
            raise ValueError("could not execute the Rust toolchain") from error
        if result.returncode:
            raise ValueError("Rust toolchain version output is invalid")
        return result.stdout

    return {
        "cargo": parse_goal04_cargo_version(version_output(cargo_path, ["-Vv"])),
        "rustc": parse_goal04_rustc_version(version_output(rustc_path, ["-vV"])),
        "cargo_config": goal04_cargo_config_context(env),
    }


def parse_goal04_cargo_version(output: str) -> dict[str, str | list[str]]:
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    if len(lines) != 8:
        raise ValueError("Cargo version output is invalid")
    headline = re.fullmatch(
        r"cargo ([0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?) "
        r"\(([0-9a-f]{7,40}) ([0-9]{4}-[0-9]{2}-[0-9]{2})\)",
        lines[0],
    )
    fields: dict[str, str] = {}
    for line, name, pattern in (
        (lines[1], "release", r"[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?"),
        (lines[2], "commit_hash", r"[0-9a-f]{40}"),
        (lines[3], "commit_date", r"[0-9]{4}-[0-9]{2}-[0-9]{2}"),
        (lines[4], "host", re.escape(GOAL04_TARGET)),
    ):
        match = re.fullmatch(rf"{name.replace('_', '-')}: ({pattern})", line)
        if match is None:
            raise ValueError("Cargo version output is invalid")
        fields[name] = match.group(1)
    if (
        headline is None
        or headline.group(1) != fields["release"]
        or not fields["commit_hash"].startswith(headline.group(2))
        or headline.group(3) != fields["commit_date"]
        or re.fullmatch(r"libgit2: [A-Za-z0-9 .():+\-]+", lines[5]) is None
        or re.fullmatch(r"libcurl: [A-Za-z0-9 .():+\-\[\]]+", lines[6]) is None
        or re.fullmatch(r"os: [A-Za-z0-9 .()\[\]\-]+", lines[7]) is None
    ):
        raise ValueError("Cargo version output is invalid")
    return {"command": ["cargo", "-Vv"], **fields}


def parse_goal04_rustc_version(output: str) -> dict[str, str | list[str]]:
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    if len(lines) != 7:
        raise ValueError("rustc version output is invalid")
    headline = re.fullmatch(
        r"rustc ([0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?) "
        r"\(([0-9a-f]{7,40}) ([0-9]{4}-[0-9]{2}-[0-9]{2})\)",
        lines[0],
    )
    if lines[1] != "binary: rustc":
        raise ValueError("rustc version output is invalid")
    fields: dict[str, str] = {}
    for line, label, name, pattern in (
        (lines[2], "commit-hash", "commit_hash", r"[0-9a-f]{40}"),
        (lines[3], "commit-date", "commit_date", r"[0-9]{4}-[0-9]{2}-[0-9]{2}"),
        (lines[4], "host", "host", re.escape(GOAL04_TARGET)),
        (lines[5], "release", "release", r"[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?"),
        (lines[6], "LLVM version", "llvm_version", r"[0-9]+(?:\.[0-9]+)+"),
    ):
        match = re.fullmatch(rf"{label}: ({pattern})", line)
        if match is None:
            raise ValueError("rustc version output is invalid")
        fields[name] = match.group(1)
    if (
        headline is None
        or headline.group(1) != fields["release"]
        or not fields["commit_hash"].startswith(headline.group(2))
        or headline.group(3) != fields["commit_date"]
    ):
        raise ValueError("rustc version output is invalid")
    return {"command": ["rustc", "-vV"], **fields}


def goal04_build_environment(target_dir: Path, variant_name: str) -> dict[str, str]:
    env = os.environ.copy()
    for name in tuple(env):
        if name.startswith(
            ("CARGO_BUILD_", "CARGO_PROFILE_", "CARGO_TARGET_")
        ) or name in {
            "CARGO_ENCODED_RUSTFLAGS",
            "RUSTC",
            "RUSTC_BOOTSTRAP",
            "RUSTDOC",
            "RUSTC_WRAPPER",
            "RUSTC_WORKSPACE_WRAPPER",
            "RUSTDOCFLAGS",
            "RUSTFLAGS",
            "RUSTUP_TOOLCHAIN",
        }:
            env.pop(name, None)
    env["CARGO_TARGET_DIR"] = str(target_dir)
    env["CARGO_INCREMENTAL"] = "0"
    if variant_name in {"opt-3", "opt-s"}:
        env["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = GOAL04_BUILD_VARIANTS[
            variant_name
        ].opt_level
    return env


def parse_goal04_dependency_graph(
    output: str,
) -> tuple[list[str], dict[str, list[str]]]:
    packages_set: set[str] = set()
    feature_sets: dict[str, set[str]] = {}
    for line in output.splitlines():
        if not line.strip():
            continue
        package, feature_text = line.rsplit("|", 1)
        name = package.split(maxsplit=1)[0]
        packages_set.add(name)
        feature_text = feature_text.removesuffix(" (*)")
        feature_sets.setdefault(name, set()).update(
            feature.strip() for feature in feature_text.split(",") if feature.strip()
        )
    packages = sorted(packages_set)
    selected_features = {
        name: sorted(feature_sets.get(name, set()))
        for name in MODEL_ATTRIBUTION_PACKAGES
        if name in packages_set
    }
    return packages, selected_features


def goal04_release_profile(variant: Goal04BuildVariant) -> dict[str, object]:
    manifest = tomllib.loads((repo_root() / "Cargo.toml").read_text(encoding="utf-8"))
    release = manifest.get("profile", {}).get("release", {})
    return {
        "name": "release",
        "opt_level": variant.opt_level,
        "codegen_units": release.get("codegen-units", 16),
        "lto": release.get("lto", False),
        "strip": release.get("strip", False),
        "panic": release.get("panic", "unwind"),
    }


def goal04_behavior(variant_name: str) -> dict[str, object]:
    if variant_name == "no-model":
        return {
            "translation_scopes": ["selection", "block", "document"],
            "model_transport": "compile-time removed",
            "lost_behavior": (
                "provider-backed translation for every scope; invocation returns the "
                "Goal 04 measurement-build unavailable diagnostic"
            ),
        }
    if variant_name == "bare":
        return {
            "translation_scopes": [],
            "model_transport": "not part of the bare shell",
            "lost_behavior": "all product behavior; this variant is a GPUI platform diagnostic",
        }
    return {
        "translation_scopes": ["selection", "block", "document"],
        "model_transport": "compiled in and available when configured",
        "lost_behavior": None,
    }


def goal04_platform_setup(variant: Goal04BuildVariant) -> dict[str, object] | None:
    if variant.artifact_kind != "application":
        return None
    return {
        "app_identity": "io.github.wxxb789.markturbo",
        "assets": "embedded Assets provider",
        "direct_composition": "disabled on Windows",
        "gpui_component": "initialized",
        "window": "same title, bounds, minimum size, kind and TitleBar options",
    }


def goal04_tokio_disposition(variant_name: str) -> str:
    if variant_name == "full":
        return "present with the unified application and model-transport feature set"
    if variant_name == "no-model":
        return (
            "may remain through non-model dependencies; this ablation claims removal only "
            "of model-added features and the genai/reqwest/rustls closure"
        )
    return "recorded as diagnostic dependency context"


def validate_bloat_evidence(
    value: object, variant_name: str, dependency_packages: set[str]
) -> None:
    if variant_name not in {"full", "no-model"}:
        if value is not None:
            raise ValueError("unexpected cargo-bloat evidence")
        return
    if not isinstance(value, dict) or set(value) != {
        "version",
        "command",
        "file_size",
        "text_section_size",
        "crates",
    }:
        raise ValueError("invalid cargo-bloat evidence")
    if not safe_metadata_text(value.get("version")):
        raise ValueError("invalid cargo-bloat version")
    variant = GOAL04_BUILD_VARIANTS[variant_name]
    if value.get("command") != goal04_bloat_command(variant):
        raise ValueError("invalid cargo-bloat command")
    if any(
        not is_exact_int(value.get(field)) or value[field] <= 0
        for field in ("file_size", "text_section_size")
    ):
        raise ValueError("invalid cargo-bloat sizes")
    crates = value.get("crates")
    if not isinstance(crates, list) or not crates:
        raise ValueError("invalid cargo-bloat crate list")
    for crate in crates:
        name = crate.get("name") if isinstance(crate, dict) else None
        if (
            not isinstance(crate, dict)
            or set(crate) != {"name", "size"}
            or not isinstance(name, str)
            or (
                name not in {"[Unknown]", "[Other MSVC attribution]"}
                and (
                    re.fullmatch(r"[A-Za-z0-9_.?-]+", name) is None
                    or name.removesuffix("?") not in dependency_packages
                )
            )
            or not is_exact_int(crate.get("size"))
            or crate["size"] < 0
        ):
            raise ValueError("invalid cargo-bloat crate record")
    crate_names = {crate["name"].removesuffix("?") for crate in crates}
    model_crates = {"genai", "reqwest", "rustls"}
    if variant_name == "full" and not {"genai", "reqwest"}.issubset(crate_names):
        raise ValueError("full cargo-bloat evidence is missing model transport")
    if variant_name == "no-model" and model_crates.intersection(crate_names):
        raise ValueError("no-model cargo-bloat evidence still contains model transport")


def normalize_goal04_bloat_crates(
    value: object, dependency_packages: set[str]
) -> list[dict[str, object]]:
    if not isinstance(value, list):
        raise ValueError("cargo-bloat crate list is invalid")
    aliases: dict[str, str | None] = {}
    for package in dependency_packages:
        alias = package.replace("-", "_")
        aliases[alias] = package if alias not in aliases else None
    totals: dict[str, int] = {}
    for item in value:
        if (
            not isinstance(item, dict)
            or set(item) != {"name", "size"}
            or not isinstance(item.get("name"), str)
            or not is_exact_int(item.get("size"))
            or item["size"] < 0
        ):
            raise ValueError("cargo-bloat crate list is invalid")
        raw_name = item["name"]
        if raw_name in {"", "[Unknown]"}:
            name = "[Unknown]"
        else:
            optional = raw_name.endswith("?")
            package = aliases.get(raw_name.removesuffix("?"))
            name = (
                f"{package}?"
                if optional and package is not None
                else package or "[Other MSVC attribution]"
            )
        totals[name] = totals.get(name, 0) + item["size"]
    return [
        {"name": name, "size": size}
        for name, size in sorted(totals.items(), key=lambda item: (-item[1], item[0]))
    ]


def validate_dependency_graph(value: object, variant_name: str) -> None:
    if not isinstance(value, dict) or set(value) != {
        "command",
        "packages",
        "selected_features",
        "tokio_disposition",
    }:
        raise ValueError("invalid dependency graph evidence")
    variant = GOAL04_BUILD_VARIANTS[variant_name]
    if value.get("command") != goal04_tree_command(variant):
        raise ValueError("invalid dependency graph command")
    packages = value.get("packages")
    if not isinstance(packages, list) or not all(
        isinstance(package, str)
        and re.fullmatch(r"[A-Za-z0-9_.-]+", package) is not None
        for package in packages
    ):
        raise ValueError("invalid dependency graph package list")
    if packages != sorted(set(packages)):
        raise ValueError("invalid dependency graph package list")
    selected = value.get("selected_features")
    if not isinstance(selected, dict):
        raise ValueError("invalid dependency graph feature attribution")
    for name, features in selected.items():
        if (
            name not in MODEL_ATTRIBUTION_PACKAGES
            or not isinstance(features, list)
            or not all(
                isinstance(feature, str)
                and re.fullmatch(r"[A-Za-z0-9_.-]+", feature) is not None
                for feature in features
            )
            or features != sorted(set(features))
        ):
            raise ValueError("invalid dependency graph feature attribution")
    if set(selected) != set(packages).intersection(MODEL_ATTRIBUTION_PACKAGES):
        raise ValueError("dependency graph feature attribution is incomplete")
    if value.get("tokio_disposition") != goal04_tokio_disposition(variant_name):
        raise ValueError("dependency graph Tokio disposition is invalid")
    model_packages = {"genai", "reqwest", "rustls"}
    if variant_name == "full" and not model_packages.issubset(packages):
        raise ValueError("full build dependency graph is missing model transport")
    if variant_name == "no-model" and model_packages.intersection(packages):
        raise ValueError("no-model dependency graph still contains model transport")


def canonical_build_evidence(evidence: dict[str, object]) -> dict[str, object]:
    validate_build_evidence(evidence)
    return {
        "schema": STARTUP_BUILD_SCHEMA,
        "created_at": evidence["created_at"],
        "variant": evidence["variant"],
        "role": evidence["role"],
        "artifact_kind": evidence["artifact_kind"],
        "target_name": evidence["target_name"],
        "source": evidence["source"],
        "cargo_lock": evidence["cargo_lock"],
        "target": evidence["target"],
        "profile": evidence["profile"],
        "toolchain": evidence["toolchain"],
        "features": evidence["features"],
        "behavior": evidence["behavior"],
        "behavior_verification": evidence["behavior_verification"],
        "platform_setup": evidence["platform_setup"],
        "build": evidence["build"],
        "dependency_graph": evidence["dependency_graph"],
        "cargo_bloat": evidence["cargo_bloat"],
        "executable": evidence["executable"],
        "pe_sections": evidence["pe_sections"],
    }


def validate_build_evidence(evidence: dict[str, object]) -> None:
    if evidence.get("schema") != STARTUP_BUILD_SCHEMA:
        raise ValueError("invalid Goal 04 build evidence schema")
    parse_evidence_time(evidence.get("created_at"), "build evidence created_at")
    variant_name = evidence.get("variant")
    if not isinstance(variant_name, str):
        raise ValueError("unknown Goal 04 build variant")
    variant = GOAL04_BUILD_VARIANTS.get(variant_name)
    if variant is None:
        raise ValueError("unknown Goal 04 build variant")
    if (
        evidence.get("role") != variant.role
        or evidence.get("artifact_kind") != variant.artifact_kind
        or evidence.get("target_name") != variant.target_name
    ):
        raise ValueError("build evidence variant contract does not match")
    validate_source_state(evidence.get("source"))
    validate_fingerprint(evidence.get("cargo_lock"), "Cargo.lock")
    validate_fingerprint(evidence.get("executable"))
    validate_pe_sections(evidence.get("pe_sections"))
    if evidence.get("target") != GOAL04_TARGET or _active_rust_target() != GOAL04_TARGET:
        raise ValueError("build evidence target does not match this toolchain")
    if evidence.get("profile") != goal04_release_profile(variant):
        raise ValueError("build evidence release profile does not match")
    validate_goal04_toolchain_context(evidence.get("toolchain"))
    if evidence.get("features") != {
        "default_features": not variant.no_default_features,
        "model_transport": variant.model_transport,
    }:
        raise ValueError("build evidence feature set does not match")
    if evidence.get("behavior") != goal04_behavior(variant_name):
        raise ValueError("build evidence behavior contract does not match")
    verification_command = goal04_behavior_verification_command(variant_name)
    expected_verification = (
        None
        if verification_command is None
        else {"command": verification_command, "passed": 1, "failed": 0}
    )
    if evidence.get("behavior_verification") != expected_verification:
        raise ValueError("build evidence behavior verification does not match")
    if evidence.get("platform_setup") != goal04_platform_setup(variant):
        raise ValueError("build evidence platform setup does not match")
    if evidence.get("build") != {
        "command": goal04_build_command(variant),
        "environment": {
            "CARGO_TARGET_DIR": "<redacted-path>",
            "CARGO_INCREMENTAL": "0",
            "CARGO_PROFILE_RELEASE_OPT_LEVEL": (
                variant.opt_level if variant_name in {"opt-3", "opt-s"} else None
            ),
        },
    }:
        raise ValueError("build evidence command does not match")
    dependency_graph = evidence.get("dependency_graph")
    validate_dependency_graph(dependency_graph, variant_name)
    assert isinstance(dependency_graph, dict)
    packages = dependency_graph["packages"]
    assert isinstance(packages, list)
    validate_bloat_evidence(evidence.get("cargo_bloat"), variant_name, set(packages))
    if isinstance(evidence.get("cargo_bloat"), dict):
        bloat = evidence["cargo_bloat"]
        executable = evidence["executable"]
        assert isinstance(bloat, dict)
        assert isinstance(executable, dict)
        if (
            bloat["file_size"] != executable["byte_count"]
            or bloat["text_section_size"] > bloat["file_size"]
        ):
            raise ValueError("cargo-bloat sizes do not match the executable")


def validate_goal04_toolchain_context(value: object) -> None:
    if not isinstance(value, dict) or set(value) != {"cargo", "rustc", "cargo_config"}:
        raise ValueError("build evidence toolchain is invalid")
    cargo = value.get("cargo")
    rustc = value.get("rustc")
    if (
        not isinstance(cargo, dict)
        or set(cargo) != {"command", "release", "commit_hash", "commit_date", "host"}
        or cargo.get("command") != ["cargo", "-Vv"]
        or not isinstance(rustc, dict)
        or set(rustc)
        != {
            "command",
            "release",
            "commit_hash",
            "commit_date",
            "host",
            "llvm_version",
        }
        or rustc.get("command") != ["rustc", "-vV"]
    ):
        raise ValueError("build evidence toolchain is invalid")
    for record in (cargo, rustc):
        if (
            not isinstance(record.get("release"), str)
            or re.fullmatch(
                r"[0-9]+\.[0-9]+\.[0-9]+(?:-[A-Za-z0-9.-]+)?",
                record["release"],
            )
            is None
            or not isinstance(record.get("commit_hash"), str)
            or re.fullmatch(r"[0-9a-f]{40}", record["commit_hash"]) is None
            or not isinstance(record.get("commit_date"), str)
            or re.fullmatch(r"[0-9]{4}-[0-9]{2}-[0-9]{2}", record["commit_date"]) is None
            or record.get("host") != GOAL04_TARGET
        ):
            raise ValueError("build evidence toolchain is invalid")
    llvm_version = rustc.get("llvm_version")
    if (
        not isinstance(llvm_version, str)
        or re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", llvm_version) is None
    ):
        raise ValueError("build evidence toolchain is invalid")
    config = value.get("cargo_config")
    if (
        not isinstance(config, dict)
        or set(config) != {"cargo_home_overridden", "files"}
        or not isinstance(config.get("cargo_home_overridden"), bool)
        or not isinstance(config.get("files"), list)
    ):
        raise ValueError("build evidence Cargo configuration is invalid")
    files = config["files"]
    seen: set[tuple[str, str]] = set()
    for record in files:
        if not isinstance(record, dict) or set(record) != {
            "scope",
            "name",
            "byte_count",
            "sha256",
        }:
            raise ValueError("build evidence Cargo configuration is invalid")
        scope = record.get("scope")
        name = record.get("name")
        byte_count = record.get("byte_count")
        sha256 = record.get("sha256")
        if (
            not isinstance(scope, str)
            or re.fullmatch(r"(?:workspace|cargo-home|ancestor-[1-9][0-9]*)", scope) is None
            or name not in {"config", "config.toml"}
            or not is_exact_int(byte_count)
            or byte_count < 0
            or not isinstance(sha256, str)
            or SHA256_PATTERN.fullmatch(sha256) is None
            or (scope, name) in seen
        ):
            raise ValueError("build evidence Cargo configuration is invalid")
        seen.add((scope, name))
    if files != sorted(files, key=lambda item: (str(item["scope"]), str(item["name"]))):
        raise ValueError("build evidence Cargo configuration is not canonical")


def load_build_evidence(
    path: Path,
    *,
    variant_name: str,
    source: dict[str, object],
    executable: Path,
) -> dict[str, object]:
    from ..native.runtime import sha256_file

    evidence = read_evidence_object(path)
    normalized = canonical_build_evidence(evidence)
    if normalized["variant"] != variant_name:
        raise ValueError("build evidence variant does not match its label")
    if normalized["source"] != source:
        raise ValueError("build evidence was captured from a different source state")
    lock = sha256_file(repo_root() / "Cargo.lock").evidence()
    if normalized["cargo_lock"] != lock:
        raise ValueError("build evidence Cargo.lock does not match")
    fingerprint = sha256_file(executable).evidence()
    if normalized["executable"] != fingerprint:
        raise ValueError("build evidence executable fingerprint does not match")
    return normalized


def goal04_test_executable(output: str, target_name: str) -> Path:
    candidates: list[Path] = []
    for line in output.splitlines():
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if (
            isinstance(message, dict)
            and message.get("reason") == "compiler-artifact"
            and isinstance(message.get("target"), dict)
            and message["target"].get("name") == target_name
            and isinstance(message.get("executable"), str)
        ):
            candidates.append(Path(message["executable"]))
    if len(candidates) != 1:
        raise ValueError("cargo did not report exactly one Goal 04 test executable")
    return candidates[0]


def _run_cargo(
    cargo: str,
    command: list[str],
    env: dict[str, str],
    failure_label: str,
) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        [cargo, *command[1:]],
        cwd=repo_root(),
        env=env,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if result.returncode:
        output = (result.stdout + result.stderr)[-8000:]
        sys.exit(f"{failure_label} failed with {result.returncode}:\n{output}")
    return result


def cmd_build_goal04(a: argparse.Namespace) -> None:
    """Create one fresh, source-bound Goal 04 executable and build manifest."""
    from ..native.runtime import inspect_pe_sections, sha256_file, write_evidence

    variant = GOAL04_BUILD_VARIANTS[a.variant]
    target_dir = a.target_dir.resolve()
    suffix = ".exe" if sys.platform == "win32" else ""
    expected_executable = (
        target_dir / GOAL04_TARGET / "release" / f"{variant.target_name}{suffix}"
        if variant.artifact_kind == "application"
        else target_dir / "goal04-artifacts" / "model-first-use.exe"
    )
    try:
        require_distinct_output_path(a.evidence, expected_executable)
    except ValueError as error:
        sys.exit(str(error))
    if target_dir.exists() and any(target_dir.iterdir()):
        sys.exit("--target-dir must be absent or empty for a fresh Goal 04 build")
    target_dir.mkdir(parents=True, exist_ok=True)

    cargo = shutil.which("cargo")
    if cargo is None:
        fallback = Path.home() / ".cargo" / "bin" / "cargo.exe"
        cargo = str(fallback) if fallback.is_file() else None
    if cargo is None:
        sys.exit("cargo not found")

    before = _active_source_state()
    command = goal04_build_command(variant)
    env = goal04_build_environment(target_dir, a.variant)
    try:
        toolchain = goal04_toolchain_context(cargo, env)
        validate_goal04_toolchain_context(toolchain)
    except ValueError as error:
        sys.exit(f"Goal 04 toolchain capture failed: {error}")

    result = _run_cargo(cargo, command, env, "Goal 04 build")
    if variant.artifact_kind == "application":
        executable = expected_executable
    else:
        try:
            built_test = goal04_test_executable(result.stdout, variant.target_name)
        except ValueError as error:
            sys.exit(str(error))
        (target_dir / "goal04-artifacts").mkdir()
        executable = expected_executable
        shutil.copy2(built_test, executable)
    if not executable.is_file():
        sys.exit("Goal 04 build did not produce its expected executable")

    behavior_verification: dict[str, object] | None = None
    verification_command = goal04_behavior_verification_command(a.variant)
    if verification_command is not None:
        verification_result = _run_cargo(
            cargo, verification_command, env, "Goal 04 behavior verification"
        )
        verification_output = verification_result.stdout + verification_result.stderr
        results = re.findall(
            r"test result: ok\. (\d+) passed; (\d+) failed;",
            verification_output,
        )
        if results != [("1", "0")]:
            sys.exit("Goal 04 behavior verification did not run exactly one passing test")
        behavior_verification = {
            "command": verification_command,
            "passed": 1,
            "failed": 0,
        }

    tree_command = goal04_tree_command(variant)
    tree_result = _run_cargo(cargo, tree_command, env, "Goal 04 dependency graph")
    try:
        packages, selected_features = parse_goal04_dependency_graph(tree_result.stdout)
    except (IndexError, ValueError):
        sys.exit("Goal 04 dependency graph returned invalid output")

    cargo_bloat: dict[str, object] | None = None
    if a.variant in {"full", "no-model"}:
        bloat_command = goal04_bloat_command(variant)
        bloat_result = _run_cargo(cargo, bloat_command, env, "Goal 04 cargo bloat")
        try:
            bloat = json.loads(bloat_result.stdout.splitlines()[-1])
            crates = normalize_goal04_bloat_crates(bloat["crates"], set(packages))
        except (IndexError, KeyError, TypeError, ValueError, json.JSONDecodeError):
            sys.exit("Goal 04 cargo bloat returned invalid JSON")
        version_result = subprocess.run(
            [cargo, "bloat", "--version"],
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            check=False,
        )
        version = version_result.stdout.strip()
        if version_result.returncode or not safe_metadata_text(version):
            sys.exit("Goal 04 could not identify the cargo-bloat version")
        if any(
            not is_exact_int(bloat.get(field)) or bloat[field] <= 0
            for field in ("file-size", "text-section-size")
        ):
            sys.exit("Goal 04 cargo bloat returned invalid size fields")
        cargo_bloat = {
            "version": version,
            "command": bloat_command,
            "file_size": bloat["file-size"],
            "text_section_size": bloat["text-section-size"],
            "crates": crates,
        }

    if _active_source_state() != before:
        sys.exit("source state changed during Goal 04 build")
    try:
        if goal04_toolchain_context(cargo, env) != toolchain:
            sys.exit("Rust toolchain or Cargo configuration changed during Goal 04 build")
    except ValueError as error:
        sys.exit(f"Goal 04 toolchain recheck failed: {error}")

    executable_fingerprint = sha256_file(executable).evidence()
    if (
        cargo_bloat is not None
        and cargo_bloat["file_size"] != executable_fingerprint["byte_count"]
    ):
        sys.exit("Goal 04 cargo bloat file size does not match the executable")

    evidence: dict[str, object] = {
        "schema": STARTUP_BUILD_SCHEMA,
        "created_at": datetime.now(UTC).isoformat(),
        "variant": a.variant,
        "role": variant.role,
        "artifact_kind": variant.artifact_kind,
        "target_name": variant.target_name,
        "source": before,
        "cargo_lock": sha256_file(repo_root() / "Cargo.lock").evidence(),
        "target": GOAL04_TARGET,
        "profile": goal04_release_profile(variant),
        "toolchain": toolchain,
        "features": {
            "default_features": not variant.no_default_features,
            "model_transport": variant.model_transport,
        },
        "behavior": goal04_behavior(a.variant),
        "behavior_verification": behavior_verification,
        "platform_setup": goal04_platform_setup(variant),
        "build": {
            "command": command,
            "environment": {
                "CARGO_TARGET_DIR": "<redacted-path>",
                "CARGO_INCREMENTAL": "0",
                "CARGO_PROFILE_RELEASE_OPT_LEVEL": (
                    variant.opt_level if a.variant in {"opt-3", "opt-s"} else None
                ),
            },
        },
        "dependency_graph": {
            "command": tree_command,
            "packages": packages,
            "selected_features": selected_features,
            "tokio_disposition": goal04_tokio_disposition(a.variant),
        },
        "cargo_bloat": cargo_bloat,
        "executable": executable_fingerprint,
        "pe_sections": inspect_pe_sections(executable),
    }
    write_evidence(a.evidence, evidence, validate_build_evidence)
    print(
        f"Goal 04 {a.variant} build: {executable_fingerprint['byte_count']} bytes  "
        f"sha256 {executable_fingerprint['sha256']}  artifact {executable}"
    )
