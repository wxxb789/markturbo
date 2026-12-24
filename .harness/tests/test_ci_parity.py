"""CI-parity proof over the real workflow YAML and the pre-push hook."""

from __future__ import annotations

import shlex
import unittest
from collections.abc import Callable, Iterable, Iterator
from typing import Any
from unittest import mock

import yaml

from markturbo_tools import checks


WORKFLOW_DIR = checks.ROOT / ".github" / "workflows"
PRE_PUSH = checks.ROOT / ".githooks" / "pre-push"
FORMAT_COMMAND = ("cargo", "fmt", "--all", "--", "--check")
SHELL_PUNCTUATION = frozenset({"&&", "||", ";", "|", "&", "(", ")", "!"})
RESTATED_CARGO = frozenset({"clippy", "check", "test", "nextest"})


def logical_lines(script: str) -> Iterator[str]:
    """Join backslash continuations so `cargo \\` + newline cannot hide a check."""

    pending = ""
    for raw in script.splitlines():
        line = raw.rstrip()
        if line.endswith("\\"):
            pending += line[:-1] + " "
            continue
        yield pending + raw
        pending = ""
    if pending:
        yield pending


def command_lines(script: str) -> Iterator[list[str]]:
    """Split a shell snippet into one token list per logical command line."""
    for raw in logical_lines(script):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        lexer = shlex.shlex(line, posix=True, punctuation_chars=";&|()")
        lexer.whitespace_split = True
        try:
            tokens = [token for token in lexer if token not in SHELL_PUNCTUATION]
        except ValueError:
            tokens = [token for token in line.split() if token not in SHELL_PUNCTUATION]
        if tokens:
            yield tokens


def tier_invocations(tokens: Iterable[str]) -> list[str]:
    """Every tier named by an `mt.py check <tier>` command in one argv."""
    arguments = list(tokens)
    tiers: list[str] = []
    for index, token in enumerate(arguments):
        if token.replace("\\", "/").rsplit("/", 1)[-1] != "mt.py":
            continue
        remainder = arguments[index + 1:index + 3]
        if len(remainder) == 2 and remainder[0] == "check":
            tiers.append(remainder[1])
    return tiers


def restated_check(tokens: Iterable[str]) -> str | None:
    """The tier-owned check one command restates, or None."""
    arguments = list(tokens)
    for index, token in enumerate(arguments):
        if (
            token == "cargo"
            and index + 1 < len(arguments)
            and arguments[index + 1] in RESTATED_CARGO
        ):
            return f"cargo {arguments[index + 1]}"
        if token in {"unittest", "pytest"}:
            return f"{token} step"
    # `git diff --check` is not restatement policed: a job that rewrites and
    # commits files (version-bump.yml) validates its own diff that way.
    return None


def restated_format(tokens: Iterable[str]) -> bool:
    """True when one command reruns the formatting check the tier owns."""
    arguments = list(tokens)
    return any(
        token == "cargo" and index + 1 < len(arguments) and arguments[index + 1] == "fmt"
        for index, token in enumerate(arguments)
    )


def normalized_expression(value: str) -> str:
    """The inner `${{ ... }}` expression, stripped and lowercased."""
    text = value.strip()
    if text.startswith("${{") and text.endswith("}}"):
        text = text[3:-2]
    return text.strip().lower()


def disabled(value: object) -> bool:
    """True when an `if:` expression can never run."""
    if value is False:
        return True
    return isinstance(value, str) and normalized_expression(value) == "false"


def soft_failure(value: object) -> bool:
    """True when `continue-on-error` can turn a failed step green."""
    if value is False:
        return False
    return not (isinstance(value, str) and normalized_expression(value) == "false")


def step_label(step: dict[str, Any], index: int) -> str:
    name = step.get("name") or step.get("uses")
    return f"step {index} ({name})" if name else f"step {index}"


def workflow_failures(name: str, document: Any, tier: str) -> list[str]:
    """Every reason one workflow is not a single-tier, honest CI entrypoint."""
    if not isinstance(document, dict):
        return [f"{name}: not a YAML mapping"]
    jobs = document.get("jobs")
    if not isinstance(jobs, dict) or not jobs:
        return [f"{name}: declares no jobs"]
    failures: list[str] = []
    tiers: list[str] = []
    for job_id, job in jobs.items():
        if not isinstance(job, dict):
            failures.append(f"{name}: job {job_id} is not a mapping")
            continue
        if "continue-on-error" in job and soft_failure(job["continue-on-error"]):
            failures.append(f"{name}: job {job_id} sets continue-on-error")
        # Allow only the named macOS job's literal pause for runner capacity.
        paused_macos = (
            name == "pull-request.yml"
            and job_id == "macos-arm64-compatibility"
            and job.get("if") is False
        )
        if "if" in job and disabled(job["if"]) and not paused_macos:
            failures.append(f"{name}: job {job_id} is disabled by its if expression")
        steps = job.get("steps", [])
        if not isinstance(steps, list):
            failures.append(f"{name}: job {job_id} has a non-list steps field")
            continue
        job_tiers: list[str] = []
        job_restatements: list[str] = []
        for index, step in enumerate(steps, start=1):
            if not isinstance(step, dict):
                failures.append(f"{name}: job {job_id} step {index} is not a mapping")
                continue
            label = step_label(step, index)
            if "continue-on-error" in step and soft_failure(step["continue-on-error"]):
                failures.append(f"{name}: job {job_id} {label} sets continue-on-error")
            if "if" in step and disabled(step["if"]):
                failures.append(f"{name}: job {job_id} {label} is disabled by its if expression")
            script = step.get("run")
            if not isinstance(script, str):
                continue
            for tokens in command_lines(script):
                job_tiers.extend(tier_invocations(tokens))
                if restated_format(tokens):
                    failures.append(
                        f"{name}: job {job_id} {label} restates cargo fmt"
                    )
                restated = restated_check(tokens)
                if restated is not None:
                    job_restatements.append(f"{restated} in {label}")
        tiers.extend(job_tiers)
        if not job_tiers:
            continue
        if len(job_tiers) != 1:
            failures.append(
                f"{name}: job {job_id} invokes a tier {len(job_tiers)} times: {job_tiers}"
            )
        if job_tiers[0] != tier:
            failures.append(
                f"{name}: job {job_id} invokes tier {job_tiers[0]!r}, expected {tier!r}"
            )
        failures.extend(f"{name}: job {job_id} restates {item}" for item in job_restatements)
    if set(tiers) != {tier}:
        failures.append(
            f"{name}: workflow runs tiers {sorted(set(tiers))}, expected only {tier!r}"
        )
    return failures


def document_tiers(document: Any) -> set[str]:
    """Every tier any step in one parsed workflow invokes."""
    tiers: set[str] = set()
    if not isinstance(document, dict):
        return tiers
    jobs = document.get("jobs")
    if not isinstance(jobs, dict):
        return tiers
    for job in jobs.values():
        if not isinstance(job, dict):
            continue
        steps = job.get("steps", [])
        if not isinstance(steps, list):
            continue
        for step in steps:
            script = step.get("run") if isinstance(step, dict) else None
            if isinstance(script, str):
                for tokens in command_lines(script):
                    tiers.update(tier_invocations(tokens))
    return tiers


def hook_failures(script: str, tier: str) -> list[str]:
    """Every reason the opt-in hook is not one clean invocation of `tier`."""
    commands = list(command_lines(script))
    tiers = [name for tokens in commands for name in tier_invocations(tokens)]
    failures: list[str] = []
    if tiers != [tier]:
        failures.append(
            f"pre-push: expected one `mt.py check {tier}` command; found {tiers or 'none'}"
        )
    for tokens in commands:
        restated = restated_check(tokens)
        if restated_format(tokens):
            failures.append("pre-push: restates cargo fmt")
        if restated is not None:
            failures.append(f"pre-push: restates {restated}")
    announced = any(
        tokens[:1] == ["echo"] and f"mt.py check {tier}" in " ".join(tokens)
        for tokens in commands
    )
    if not announced:
        failures.append(f"pre-push: does not print the tier it ran ({tier})")
    return failures


def recorded_commands(tier_function: Callable[[], None]) -> list[tuple[str, ...]]:
    """Run one tier with every subprocess recorded instead of executed."""
    commands: list[tuple[str, ...]] = []

    def record(command: Iterable[str], **_: object) -> None:
        commands.append(tuple(command))

    ok = checks.check_result.CheckResult("PASS", "ok")
    with (
        mock.patch.object(checks, "check_diff"),
        mock.patch.object(checks.lockfile_hygiene, "run", return_value=ok),
        mock.patch.object(checks.gitleaks_secrets, "run", return_value=ok),
        mock.patch.object(checks, "run_tooling_suite"),
        mock.patch.object(checks, "require_nextest"),
        mock.patch.object(checks, "cargo", side_effect=lambda *args: ("cargo", *args)),
        mock.patch.object(checks, "run", side_effect=record),
    ):
        tier_function()
    return commands


class WorkflowParityTests(unittest.TestCase):
    def load(self, name: str) -> Any:
        return yaml.safe_load((WORKFLOW_DIR / name).read_text(encoding="utf-8"))

    def test_the_declared_tiers_are_real_runner_tiers(self) -> None:
        self.assertEqual(checks.CI_TIERS["pull-request.yml"], checks.CI_TIER)
        for tier in (*checks.CI_TIERS.values(), checks.PRE_PUSH_TIER):
            self.assertIn(tier, checks.CHECKS)

    def test_each_validation_workflow_invokes_one_tier_without_restating_checks(self) -> None:
        for name, tier in checks.CI_TIERS.items():
            with self.subTest(workflow=name):
                self.assertEqual(workflow_failures(name, self.load(name), tier), [])

    def test_the_mapping_covers_every_workflow_that_invokes_a_tier(self) -> None:
        for path in sorted(WORKFLOW_DIR.glob("*.yml")):
            document = yaml.safe_load(path.read_text(encoding="utf-8"))
            tiers = document_tiers(document)
            if path.name in checks.CI_TIERS:
                self.assertEqual(tiers, {checks.CI_TIERS[path.name]}, path.name)
            else:
                self.assertEqual(
                    tiers,
                    set(),
                    f"{path.name} invokes a tier that checks.CI_TIERS does not declare",
                )


class PrePushParityTests(unittest.TestCase):
    def test_the_hook_runs_only_the_cheap_tier(self) -> None:
        script = PRE_PUSH.read_text(encoding="utf-8")
        self.assertEqual(hook_failures(script, checks.PRE_PUSH_TIER), [])


class ParityMutationTests(unittest.TestCase):
    """The parity proof must fail on each way the composition used to drift."""

    document: Any
    script: str

    def setUp(self) -> None:
        self.document = yaml.safe_load(
            (WORKFLOW_DIR / "pull-request.yml").read_text(encoding="utf-8")
        )
        self.script = PRE_PUSH.read_text(encoding="utf-8")

    def preflight_steps(self) -> list[dict[str, Any]]:
        return self.document["jobs"]["preflight"]["steps"]

    def workflow_errors(self) -> list[str]:
        return workflow_failures("pull-request.yml", self.document, checks.CI_TIER)

    def test_rejects_a_second_formatting_step(self) -> None:
        self.preflight_steps().append(
            {"name": "Check formatting", "run": "cargo fmt --all -- --check"}
        )
        self.assertTrue(
            any("restates cargo fmt" in failure for failure in self.workflow_errors())
        )

    def test_rejects_a_separate_formatting_job(self) -> None:
        self.document["jobs"]["fmt"] = {
            "name": "fmt",
            "runs-on": "ubuntu-24.04",
            "steps": [{"name": "Format", "run": "cargo fmt --all -- --check"}],
        }
        self.assertTrue(
            any("restates cargo fmt" in failure for failure in self.workflow_errors())
        )

    def test_rejects_a_backslash_continued_formatting_command(self) -> None:
        self.preflight_steps().append(
            {"name": "Format", "run": "cargo \\\n  fmt --all -- --check"}
        )
        self.assertTrue(
            any("restates cargo fmt" in failure for failure in self.workflow_errors())
        )

    def test_rejects_a_restated_individual_check(self) -> None:
        self.preflight_steps().append(
            {"name": "Clippy", "run": "cargo clippy --profile ci --workspace --all-targets"}
        )
        self.assertTrue(
            any("restates cargo clippy" in failure for failure in self.workflow_errors())
        )

    def test_rejects_a_second_tier_invocation(self) -> None:
        self.preflight_steps().append(
            {"name": "Check docs", "run": ".harness/mt.py check doc"}
        )
        failures = self.workflow_errors()
        self.assertTrue(any("invokes a tier 2 times" in failure for failure in failures))
        self.assertTrue(any("workflow runs tiers" in failure for failure in failures))

    def test_rejects_a_workflow_without_the_tier(self) -> None:
        self.document["jobs"]["preflight"]["steps"] = [
            step
            for step in self.preflight_steps()
            if not (isinstance(step.get("run"), str) and "mt.py" in step["run"])
        ]
        self.assertTrue(
            any("workflow runs tiers []" in failure for failure in self.workflow_errors())
        )

    def test_rejects_disabled_jobs_and_steps(self) -> None:
        for label, mutate in (
            ("job flag", lambda: self.document["jobs"]["clippy"].__setitem__("if", False)),
            (
                "job expression",
                lambda: self.document["jobs"]["clippy"].__setitem__("if", "${{ false }}"),
            ),
            (
                "step flag",
                lambda: self.document["jobs"]["preflight"]["steps"][0].__setitem__(
                    "if", False
                ),
            ),
            (
                "step expression",
                lambda: self.document["jobs"]["preflight"]["steps"][0].__setitem__(
                    "if", "${{ false }}"
                ),
            ),
            (
                "step compact expression",
                lambda: self.document["jobs"]["preflight"]["steps"][0].__setitem__(
                    "if", "${{false}}"
                ),
            ),
            (
                "step padded expression",
                lambda: self.document["jobs"]["preflight"]["steps"][0].__setitem__(
                    "if", "${{  false  }}"
                ),
            ),
        ):
            with self.subTest(case=label):
                self.setUp()
                mutate()
                self.assertTrue(
                    any("is disabled" in failure for failure in self.workflow_errors())
                )

    def test_rejects_continue_on_error_on_a_job_or_step(self) -> None:
        def set_step_soft_failure(value: object) -> None:
            self.document["jobs"]["preflight"]["steps"][0]["continue-on-error"] = value

        for label, mutate in (
            (
                "job",
                lambda: self.document["jobs"]["preflight"].__setitem__(
                    "continue-on-error", True
                ),
            ),
            ("step spaced expression", lambda: set_step_soft_failure("${{ true }}")),
            ("step compact expression", lambda: set_step_soft_failure("${{true}}")),
            ("step padded expression", lambda: set_step_soft_failure("${{  true  }}")),
        ):
            with self.subTest(case=label):
                self.setUp()
                mutate()
                self.assertTrue(
                    any("sets continue-on-error" in failure for failure in self.workflow_errors())
                )

    def test_accepts_an_explicitly_disabled_soft_failure_expression(self) -> None:
        self.document["jobs"]["preflight"]["steps"][0]["continue-on-error"] = "${{  false  }}"
        self.assertEqual(self.workflow_errors(), [])

    def test_rejects_a_hook_with_a_second_formatting_step(self) -> None:
        script = self.script + "\ncargo fmt --all -- --check\n"
        self.assertTrue(
            any("restates cargo fmt" in failure for failure in hook_failures(script, "fast"))
        )

    def test_rejects_a_backslash_continued_hook_formatting_step(self) -> None:
        script = self.script + "\ncargo \\\n  fmt --all -- --check\n"
        self.assertTrue(
            any("restates cargo fmt" in failure for failure in hook_failures(script, "fast"))
        )

    def test_rejects_a_hook_that_does_not_run_the_tier(self) -> None:
        script = self.script.replace(
            "if ! uv run --locked --project .harness .harness/mt.py check fast; then",
            "if ! true; then",
        )
        self.assertTrue(
            any(
                "expected one" in failure
                for failure in hook_failures(script, "fast")
            )
        )

    def test_rejects_a_hook_that_runs_another_tier(self) -> None:
        script = self.script.replace("check fast", "check doc")
        self.assertTrue(any("expected one" in failure for failure in hook_failures(script, "fast")))

    def test_rejects_a_hook_that_does_not_print_its_tier(self) -> None:
        script = self.script.replace('echo "pre-push: running mt.py check fast"', "true")
        self.assertTrue(
            any(
                "does not print the tier" in failure
                for failure in hook_failures(script, "fast")
            )
        )


class TierCompositionTests(unittest.TestCase):
    def test_the_cheap_tier_owns_the_rustfmt_check(self) -> None:
        self.assertIn(FORMAT_COMMAND, recorded_commands(checks.fast))

    def test_no_tier_runs_the_rustfmt_check_twice(self) -> None:
        for tier in (checks.fast, checks.doc, checks.ci):
            with self.subTest(tier=tier.__name__):
                self.assertEqual(recorded_commands(tier).count(FORMAT_COMMAND), 1)


if __name__ == "__main__":
    unittest.main()
