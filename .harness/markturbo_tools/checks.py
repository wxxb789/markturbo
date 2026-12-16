"""Explicit, platform-aware validation commands for ``.harness/mt.py``."""

from __future__ import annotations

import concurrent.futures
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from collections.abc import Iterable, Mapping, Sequence
from pathlib import Path

from . import privacy


HARNESS = Path(os.path.realpath(__file__)).parents[1]
ROOT = HARNESS.parent
if str(HARNESS) not in sys.path:
    sys.path.insert(0, str(HARNESS))

from lib import (
    eol_hygiene,
    lockfile_hygiene,
    proc,
    python_static,
    result as check_result,
    secrets as gitleaks_secrets,
    source_loc,
)

CARGO_FALLBACK = Path.home() / ".cargo" / "bin" / (
    "cargo.exe" if sys.platform == "win32" else "cargo"
)
DEFAULT_TIMEOUT_SECS = 600.0
RUST_TIMEOUT_SECS = 1800.0


def harness_env() -> dict[str, str]:
    """Copy the environment with `.harness` importable from any working directory."""

    env = dict(os.environ)
    inherited = [entry for entry in env.get("PYTHONPATH", "").split(os.pathsep) if entry]
    env["PYTHONPATH"] = os.pathsep.join([str(HARNESS), *inherited])
    return env


class CheckFailure(RuntimeError):
    """A required command could not start or returned a non-zero status."""


# This list is intentionally not discovery-driven. These tests gate ordinary
# product and tooling changes.
TOOLING_TESTS = (
    "tests.test_checks",
    "tests.test_ci_parity",
    "tests.test_harness_contract",
    "tests.test_privacy",
    "tests.test_cli",
    "tests.test_evaluation",
    "tests.test_revision_evaluation",
    "tests.test_perf_fixtures",
    "tests.test_recovery_capacity",
    "tests.test_probe",
    "tests.test_goal04_evidence",
    "tests.test_release",
    "tests.test_native_selectors",
    "tests.test_native_visual",
    "tests.test_arch_metrics",
)

# Native harness unit tests describe a Windows automation path that does not run
# on PRs. Run them only when changing the harness, not for every product change.
NATIVE_TOOLING_TESTS = (
    "tests.test_native_evidence",
    "tests.test_native_runtime_execution",
    "tests.test_native_runtime_session",
    "tests.test_native_runtime_process",
    "tests.test_native_runtime_clipboard",
    "tests.test_native_runtime_uia",
    "tests.test_native_runtime_uia_editor",
    "tests.test_native_runtime_uia_guards",
    "tests.test_native_goal02",
    "tests.test_native_goal03",
    "tests.test_native_goal03_picker",
    "tests.test_native_goal06",
    "tests.test_native_goal07",
    "tests.test_native_goal07_phases",
    "tests.test_native_goal07_fixture_script",
    "tests.test_native_goal07_steps",
    "tests.test_native_goal07_provider",
)


def run(
    command: Iterable[str],
    *,
    cwd: Path = ROOT,
    capture_stdout: bool = False,
    echo: bool = True,
) -> str:
    args = list(command)
    if echo:
        print("+", subprocess.list2cmdline(args), flush=True)
    outcome = proc.run_cmd(args, cwd, timeout=RUST_TIMEOUT_SECS)
    if outcome.setup_error:
        raise CheckFailure(f"could not start {args[0]!r}: {outcome.stderr}")
    if not capture_stdout:
        if outcome.stdout:
            print(outcome.stdout, end="", file=sys.stdout if echo else sys.stderr, flush=True)
        if outcome.stderr:
            print(outcome.stderr, end="", file=sys.stderr, flush=True)
    elif outcome.stderr:
        print(outcome.stderr, end="", file=sys.stderr, flush=True)
    if outcome.timed_out:
        raise CheckFailure(outcome.timeout_detail)
    if outcome.returncode:
        raise CheckFailure(f"command failed with exit code {outcome.returncode}: {args[0]}")
    return outcome.stdout


def cargo(*args: str) -> tuple[str, ...]:
    executable = shutil.which("cargo")
    if executable is None and CARGO_FALLBACK.is_file():
        executable = str(CARGO_FALLBACK)
    if executable is None:
        raise CheckFailure("cargo was not found on PATH or under ~/.cargo/bin")
    return (executable, *args)


def require_nextest() -> None:
    try:
        run(cargo("nextest", "--version"), capture_stdout=True)
    except CheckFailure as error:
        raise CheckFailure(
            f"cargo nextest is not usable ({error}); "
            "install it with: cargo install cargo-nextest --locked"
        ) from None


def test_shards(test_ids: list[str], workers: int) -> list[list[str]]:
    """Partition sorted IDs deterministically, one shard per worker."""

    ordered = sorted(test_ids)
    count = max(1, min(workers, len(ordered)))
    return [ordered[index::count] for index in range(count)]


def run_tooling_suite(modules: Iterable[str]) -> None:
    """Run independent unittest modules in parallel shards.

    The suite is a set of pure, process-isolated tests: modules do not share
    mutable state and each test owns its temporary paths. Splitting the flattened
    IDs keeps one slow module from serializing the whole gate.
    """

    root = str(HARNESS)
    if root not in sys.path:
        sys.path.insert(0, root)
    suite = unittest.defaultTestLoader.loadTestsFromNames(tuple(modules))

    def ids(item: unittest.TestSuite | unittest.TestCase) -> Iterable[str]:
        if isinstance(item, unittest.TestSuite):
            for child in item:
                yield from ids(child)
        else:
            yield item.id()

    test_ids = sorted(ids(suite))
    if not test_ids:
        return
    workers = min(8, os.cpu_count() or 1, len(test_ids))
    shards = test_shards(test_ids, workers)
    started = time.perf_counter()
    with tempfile.TemporaryDirectory(prefix="markturbo-tests-") as temporary:
        commands: list[tuple[str, ...]] = []
        for index, shard in enumerate(shards):
            path = Path(temporary) / f"shard-{index}.txt"
            path.write_text("\n".join(shard) + "\n", encoding="utf-8")
            commands.append(
                (sys.executable, "-m", "markturbo_tools.test_shard", str(path))
            )
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            futures = [
                pool.submit(
                    proc.run_cmd,
                    command,
                    ROOT,
                    env=harness_env(),
                    timeout=DEFAULT_TIMEOUT_SECS,
                )
                for command in commands
            ]
            results = [future.result() for future in futures]
    failures = [
        (index, result)
        for index, result in enumerate(results)
        if result.setup_error or result.timed_out or result.returncode != 0
    ]
    elapsed = time.perf_counter() - started
    if failures:
        for index, result in failures:
            print(f"shard {index} failed:", file=sys.stderr)
            if result.stdout:
                print(result.stdout, file=sys.stderr)
            if result.stderr:
                print(result.stderr, file=sys.stderr)
        raise CheckFailure(f"{len(failures)} of {len(shards)} tooling test shards failed")
    print(
        f"tooling tests: {len(test_ids)} passed in {elapsed:.1f}s "
        f"across {len(shards)} shards"
    )


def diff_range(
    *,
    base: str | None = None,
    head: str | None = None,
    environment: Mapping[str, str] | None = None,
) -> tuple[str, str] | None:
    """Resolve an explicit CLI range or the CI `BASE_SHA`/`HEAD_SHA` pair."""

    if base is None and head is None:
        env: Mapping[str, str] = os.environ if environment is None else environment
        base = env.get("BASE_SHA")
        head = env.get("HEAD_SHA")
    if base is None and head is None:
        return None
    if base is None or head is None:
        raise CheckFailure("--base and --head, or BASE_SHA and HEAD_SHA, must be provided together")
    return (base, head)


def check_diff(*, base: str | None = None, head: str | None = None) -> None:
    """Check local worktree/index whitespace or one explicit CI revision range."""

    revision_range = diff_range(base=base, head=head)
    if revision_range is not None:
        run(("git", "diff", "--check", *revision_range))
        return
    run(("git", "diff", "--check"))
    run(("git", "diff", "--cached", "--check"))


def format_check() -> None:
    """Check Rust formatting; the cheap tier owns it exactly once."""

    run(cargo("fmt", "--all", "--", "--check"))


def _run_tier_specs(
    tier: str,
    *,
    base: str | None = None,
    head: str | None = None,
    root: Path | None = None,
    ci_mode: bool | None = None,
) -> None:
    """Execute every ``CHECK_SPECS`` entry for ``tier`` and raise ``CheckFailure`` on failure."""
    ctx = check_result.CheckContext(
        root=ROOT if root is None else root,
        ci=_ci_from_env() if ci_mode is None else ci_mode,
        base=base,
        head=head,
    )
    ok, _setup_error, _partial, executed = check_result.execute_checks(
        specs_for_tier(tier), ctx
    )
    if not ok:
        failed = [item for item in executed if item.status == "FAIL"]
        if failed:
            first = failed[0]
            detail = "\n".join((first.detail, *first.lines)).strip()
            raise CheckFailure(detail or f"check {first.spec.id} failed")
        raise CheckFailure(f"tier {tier!r} failed")


def fast(*, base: str | None = None, head: str | None = None) -> None:
    _run_tier_specs("fast", base=base, head=head)


def _ci_from_env() -> bool:
    return os.environ.get("CI", "").strip().lower() in {"1", "true", "yes"}


def _run_step(fn: object, detail_ok: str) -> check_result.CheckResult:
    try:
        fn()  # type: ignore[operator]
    except CheckFailure as error:
        lines = tuple(line for line in str(error).splitlines() if line.strip())
        return check_result.CheckResult("FAIL", lines[0] if lines else str(error), lines[1:])
    return check_result.CheckResult("PASS", detail_ok)


def _check_lockfile_hygiene_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return lockfile_hygiene.run(ctx)


def _check_eol_hygiene_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return eol_hygiene.run(ctx)


def _check_source_loc_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return source_loc.run(ctx)


def _check_python_lint_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return python_static.run_ruff(ctx)


def _check_python_typecheck_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return python_static.run_pyright(ctx)


def _check_secrets_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return gitleaks_secrets.run(ctx)


def _check_diff_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(lambda: check_diff(base=ctx.base, head=ctx.head), "diff whitespace clean")


def _check_tooling_tests_spec(_ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(lambda: run_tooling_suite(TOOLING_TESTS), "tooling tests passed")


def _check_native_tests_spec(_ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(lambda: run_tooling_suite(NATIVE_TOOLING_TESTS), "native unit tests passed")


def _check_rustfmt_spec(_ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(format_check, "cargo fmt clean")


def _check_mt_core_spec(_ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(
        lambda: run(cargo("test", "--profile", "ci", "-p", "mt-core", "--locked")),
        "mt-core tests passed",
    )


def _check_rust_ci_spec(_ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(lambda: rust_checks("ci"), "clippy and nextest suites passed (ci)")


def _check_rust_release_spec(_ctx: check_result.CheckContext) -> check_result.CheckResult:
    return _run_step(
        lambda: rust_checks("release"), "clippy and nextest suites passed (release)"
    )


def _check_release_and_privacy_spec(ctx: check_result.CheckContext) -> check_result.CheckResult:
    try:
        binary = build_release_binary()
        outcome = privacy.scan(ctx.root, binary, require_sentinels=ctx.ci)
    except (CheckFailure, privacy.PrivacyScanError) as error:
        lines = tuple(line for line in str(error).splitlines() if line.strip())
        return check_result.CheckResult("FAIL", lines[0] if lines else str(error), lines[1:])
    return check_result.CheckResult(outcome.status, outcome.detail)


CHECK_SPECS: tuple[check_result.CheckSpec, ...] = (
    check_result.CheckSpec(
        "diff-whitespace",
        "Git diff whitespace check",
        ("fast", "doc", "ci", "native", "full"),
        _check_diff_spec,
    ),
    check_result.CheckSpec(
        "eol-hygiene",
        "LF / EOL hygiene over tracked text files (git ls-files --eol + raw CR)",
        ("fast", "doc", "ci", "full"),
        _check_eol_hygiene_spec,
    ),
    check_result.CheckSpec(
        "source-loc",
        "Hand-written source/config files <= 1,000 LOC",
        ("fast", "doc", "ci", "full"),
        _check_source_loc_spec,
    ),
    check_result.CheckSpec(
        "lockfile-hygiene",
        "Lockfiles free of corporate feeds and sha1- hashes",
        ("fast", "doc", "ci", "full"),
        _check_lockfile_hygiene_spec,
    ),
    check_result.CheckSpec(
        "python-lint",
        "Python static lint (ruff) over .harness/",
        ("fast", "doc", "ci", "full"),
        _check_python_lint_spec,
    ),
    check_result.CheckSpec(
        "python-typecheck",
        "Python static typecheck (pyright) over core .harness/ modules",
        ("fast", "doc", "ci", "full"),
        _check_python_typecheck_spec,
    ),
    check_result.CheckSpec(
        "secrets",
        "Secret scan (gitleaks, .gitleaks.toml)",
        ("fast", "doc", "ci", "full"),
        _check_secrets_spec,
        required=False,
    ),
    check_result.CheckSpec(
        "tooling-tests",
        "Parallel Python tooling unit tests",
        ("fast", "doc", "ci", "full"),
        _check_tooling_tests_spec,
    ),
    check_result.CheckSpec(
        "native-tests",
        "Parallel native-harness unit tests",
        ("native",),
        _check_native_tests_spec,
    ),
    check_result.CheckSpec(
        "rustfmt",
        "Rust formatting check (cargo fmt --check)",
        ("fast", "doc", "ci", "full"),
        _check_rustfmt_spec,
    ),
    check_result.CheckSpec(
        "mt-core",
        "Headless mt-core tests (ci profile)",
        ("doc",),
        _check_mt_core_spec,
    ),
    check_result.CheckSpec(
        "rust-ci",
        "Optimized Clippy and nextest suites (ci profile)",
        ("ci",),
        _check_rust_ci_spec,
    ),
    check_result.CheckSpec(
        "rust-release",
        "Release-profile Clippy and nextest suites",
        ("full",),
        _check_rust_release_spec,
    ),
    check_result.CheckSpec(
        "release-privacy",
        "Release build and environment-sentinel privacy scan",
        ("full",),
        _check_release_and_privacy_spec,
        required=False,
    ),
)


def specs_for_tier(tier: str) -> list[check_result.CheckSpec]:
    return [spec for spec in CHECK_SPECS if tier in spec.groups]


def run_tier_report(
    tier: str,
    *,
    base: str | None = None,
    head: str | None = None,
    as_json: bool = False,
    root: Path | None = None,
    ci_mode: bool | None = None,
) -> int:
    """Execute all checks for ``tier`` and print the standard human or JSON report."""
    selected = specs_for_tier(tier)
    ctx = check_result.CheckContext(
        root=ROOT if root is None else root,
        ci=_ci_from_env() if ci_mode is None else ci_mode,
        base=base,
        head=head,
    )
    if as_json:
        # Keep stdout strictly a single JSON document when --json is requested.
        from contextlib import redirect_stdout

        with redirect_stdout(sys.stderr):
            ok, setup_error, partial, executed = check_result.execute_checks(selected, ctx)
    else:
        ok, setup_error, partial, executed = check_result.execute_checks(selected, ctx)
    if as_json:
        print(check_result.render_json(ok, partial, executed))
    else:
        print(check_result.render_human(ok, partial, executed))
    if setup_error:
        return check_result.EXIT_SETUP
    return check_result.EXIT_OK if ok else check_result.EXIT_FAILED


def format_check_list(tier: str | None = None, *, as_json: bool = False) -> str:
    selected: Sequence[check_result.CheckSpec] = (
        CHECK_SPECS if tier is None else specs_for_tier(tier)
    )
    groups = tuple(CHECKS)
    return check_result.render_list(selected, groups, as_json=as_json)


def doc(*, base: str | None = None, head: str | None = None) -> None:
    """Validate the headless core without compiling the desktop app."""

    _run_tier_specs("doc", base=base, head=head)


def rust_commands(profile: str) -> tuple[tuple[str, ...], ...]:
    return (
        cargo("clippy", "--profile", profile, "--workspace", "--all-targets", "--locked"),
        cargo(
            "nextest", "run", "--locked", "--cargo-profile", profile,
            "-p", "mt-core", "--features", "model-transport,test-support",
        ),
        cargo(
            "nextest", "run", "--locked", "--cargo-profile", profile,
            "-p", "mt-app", "--lib", "--bins", "--test", "suite",
        ),
    )


def rust_checks(profile: str) -> None:
    # `fast` already ran the formatting check; this compiles and tests only.
    require_nextest()
    for command in rust_commands(profile):
        run(command)


def ci(*, base: str | None = None, head: str | None = None) -> None:
    _run_tier_specs("ci", base=base, head=head)


def native(*, base: str | None = None, head: str | None = None) -> None:
    """Native-harness unit tests only; not the native acceptance run."""

    _run_tier_specs("native", base=base, head=head)


def build_release_binary() -> Path:
    """Use Cargo's artifact path, including custom target directories/triples."""

    output = run(
        cargo(
            "build", "--release", "--locked", "-p", "mt-app", "--bin", "markturbo",
            "--message-format=json-render-diagnostics",
        ),
        capture_stdout=True,
    )
    binaries: set[Path] = set()
    for line in output.splitlines():
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            raise CheckFailure("cargo build returned invalid artifact output") from None
        if (
            isinstance(message, dict)
            and message.get("reason") == "compiler-artifact"
            and message.get("target", {}).get("name") == "markturbo"
            and "bin" in message.get("target", {}).get("kind", [])
            and message.get("executable")
        ):
            binaries.add(Path(message["executable"]))
    if len(binaries) != 1:
        raise CheckFailure("cargo build did not report exactly one markturbo executable")
    binary = binaries.pop()
    if not binary.is_file():
        raise CheckFailure(f"release build completed without {binary}")
    return binary


def full(*, base: str | None = None, head: str | None = None) -> None:
    _run_tier_specs("full", base=base, head=head)


CHECKS = {
    "fast": fast,
    "doc": doc,
    "ci": ci,
    "native": native,
    "full": full,
}

# Each validation workflow invokes exactly one tier and never restates its
# checks. `fast` owns whitespace, Rust formatting and the tooling suite, so the
# pull-request preflight and the opt-in pre-push hook run it without adding a
# standalone `cargo fmt` composition. `.harness/tests/test_ci_parity.py` asserts
# this mapping against the real workflow YAML and hook script.
CI_TIERS = {
    "pull-request.yml": "fast",
    "nightly.yml": "ci",
    "release.yml": "fast",
    "version-bump.yml": "fast",
}
CI_TIER = CI_TIERS["pull-request.yml"]
PRE_PUSH_TIER = "fast"


def run_check(tier: str, *, base: str | None = None, head: str | None = None) -> None:
    """Run one named tier, preserving the optional CI revision range."""

    CHECKS[tier](base=base, head=head)
