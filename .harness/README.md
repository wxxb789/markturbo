# MarkTurbo harness

One command tells a human, an agent or CI whether the tree passes:

```sh
uv run --locked --project .harness .harness/mt.py check <tier>
```

`mt.py` resolves the repository root from its own file, so it works from the
repository root, a subdirectory or `$TEMP`. `.harness/pyproject.toml` and
`.harness/uv.lock` pin the Python environment; `--locked` refuses a stale lock.
The extended command reference is [docs/harness.md](../docs/harness.md).

## Tiers

| Tier | Runs |
| --- | --- |
| `fast` | whitespace over the worktree/index, the explicit tooling tests, `cargo fmt --check` |
| `doc` | `fast` plus locked `mt-core` tests in the `ci` profile; never compiles `mt-app` |
| `ci` | `fast`, optimized Clippy and both nextest suites in the `ci` profile |
| `native` | whitespace and the native-harness unit tests only; not acceptance |
| `full` | `fast`, release-profile Clippy/tests, a locked release build and the privacy scan |

`check fast` also takes `--base <sha> --head <sha>`; CI supplies the pair in
`BASE_SHA`/`HEAD_SHA`, so a revision range is checked instead of the local index.

## Verdict

The runner prints every command before it runs it and exits `0` when all of
them passed, `1` when a check failed and `2` for a bad invocation. There are no
waivers and no optional checks: every command in a tier is required, so a
missing tool fails the run instead of skipping. The test list is explicit in
`markturbo_tools/checks.py`; discovery never adds native acceptance to a gate.
Test totals are not documented here: the command output is the evidence.

## CI wiring

Each workflow calls one tier and never restates its commands:

| Workflow | Tier |
| --- | --- |
| `pull-request.yml` | `fast` (preflight) |
| `nightly.yml` | `ci` |
| `release.yml`, `version-bump.yml` | `fast` |

`.githooks/pre-push` runs `fast` once enabled with
`git config core.hooksPath .githooks`. `tests/test_ci_parity.py` parses those
YAML files and the hook, and fails when either mapping drifts.

## Platform limits

`fast`, `doc`, `ci` and `full` are portable. The `native` unit tests describe a
Windows automation path; they run anywhere but prove harness logic only. Real
acceptance (`accept`, `visual`, `probe`) needs Windows 11 x64 on an active,
unlocked interactive desktop with `pywinauto`; see
[docs/verification.md](../docs/verification.md).
