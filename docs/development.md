# Development and validation

This is the validation cadence for AGENTS.md and the ordered goals. It changes
when evidence is collected, not PRODUCT.md's safety, usefulness, visual or
release acceptance criteria. Historical reports are evidence for their named
revision, not commands to rerun every time.

## Short development loop

1. Identify the behavior, relevant goal and smallest affected boundary. A small
   fix needs a brief plan in the PR, not another goal or design document.
2. Implement and run focused tests. Keep state transitions, source identity,
   parsing, patch validation and request construction independent of native UI
   where practical. Use deterministic provider fixtures without credentials.
   For Rust ownership moves, follow `.agents/skills/rust-quality/SKILL.md` to
   migrate callers and preserve failure semantics before running the gate.
3. Review the diff once for unnecessary abstraction and duplicated validation.
   Remove machinery that provides no distinct correctness or product benefit.
4. Run the applicable tier once on the settled change; let PR CI provide the
   cross-platform gate. Report remaining acceptance separately, then move on.

| Change | Local default | Native verification |
| --- | --- | --- |
| Documentation or Python tooling | `check fast` | None unless native harness behavior changed |
| Native acceptance harness code | `check native` | Harness unit tests only; acceptance stays milestone-bound |
| `mt-core` logic | `check doc` | None for headless domain behavior alone |
| App logic, Rust dependency or build configuration | Focused tests, then `check ci` | Only affected native boundaries |
| Layout, strings or ordinary controls | Relevant logic/i18n tests; inspect the changed state | Focused manual smoke when available; full Goal 09 matrix at the visual milestone |
| Save/recovery, focus/IME, clipboard, WebView, consent or credentials | Deterministic regressions plus `check ci` | Affected Windows workflows before accepting that capability |
| Integrated milestone/public-quality release | `check full` | Applicable native suites, clean-machine and product evidence on the final artifact |

`check fast` compiles no Rust; its only Rust step is the formatting check.
`check doc` does not validate `mt-app`.
`check native` validates only native acceptance harness code; it does not run a
desktop or an executable. Neither `check ci` nor `check full` launches a GUI.

Per-PR CI runs one platform per tier instead of the workspace suite on every
platform, and it splits `check ci` into parallel shards. Linux keeps the
authoritative Rust gate as four jobs: `preflight` (`check fast`, which includes
`cargo fmt --all -- --check`), `clippy` (`cargo clippy --profile ci --workspace
--all-targets --locked`), `mt-core tests` (`cargo test --profile ci -p mt-core
--features model-transport,test-support --locked`) and `mt-app tests` (`cargo
nextest run --locked --cargo-profile ci -p mt-app --lib --bins --test suite`).
The local `check ci` runs the same checks in sequence: `check fast` (formatting
included), the `cargo nextest --version` preflight, the same Clippy command,
then the two suites under nextest instead of the `mt-core` job's plain `cargo
test` runner.
Every heavier job needs `preflight`, so a whitespace or formatting error fails
in about two minutes instead of after the workspace has compiled. Windows 11 x64 runs the app/UI suite (`cargo nextest
run --locked --cargo-profile ci -p mt-app --lib --bins --test suite`, plus
`-p mt-core --features model-transport,test-support`); the separate
`macos-15` arm64 job
runs the `mt-core` suite under `cargo nextest`, builds the release executable
and verifies the Mach-O arm64 slice. The macOS app suites and the
release-profile app suite no longer run per PR:
`.github/workflows/nightly.yml` (schedule plus manual dispatch) reruns the
combined `check ci` on `ubuntu-24.04`, the workspace suites under
`cargo nextest` and
`cargo nextest run --locked --cargo-profile release -p mt-app --lib --test
suite` on `macos-15` and `windows-2025`, as a non-blocking safety net
rather than a PR gate. `suite` links every `crates/mt-app/tests/*.rs`
file into one binary, because every test binary links the whole app; plain
`cargo test` builds it as the crate's one test target (`autotests = false`
keeps the per-file targets from existing), and nextest gives each of these
tests its own process for the environment they set. The nightly run
is also what saves the rust-cache entries the PR jobs restore; PR jobs only
restore. The PR workflow
classifies the diff before it spends runner time, in two steps. When every
changed path is under `docs/**` or is a Markdown file at the repository root,
only `preflight` runs and the Rust jobs are skipped; a draft pull request stops
at `preflight` as well, and marking it ready for review re-runs the workflow so
the Rust checks still happen. Markdown under `sample/` or `fixtures/` counts as
code, because the sample is embedded into the executable and the fixtures are
read by tests.
Among code changes, the expensive app suites and the cross-platform builds
additionally require a path that can change what a Rust build produces
(`crates/**`, `vendor/**`, a Cargo manifest or lock, `rust-toolchain*`), so a
script-, installer- or workflow-only change runs only `preflight`, `clippy` and
the `mt-core` shard while the nightly workflow keeps the full combinations
covered. None of these jobs is native acceptance, and none produces an
installable `.app`. Windows 11 x64 remains the public-quality target.

### Local-first loop

This machine is several times faster than a CI runner, so the fast path is to
run the affected tier before pushing and let CI confirm it. Measured on the
development desktop (Windows 11 x64, 16 cores, warm `target/ci`):

```sh
cargo nextest run --locked --cargo-profile ci -p mt-app --lib --bins --test suite   # ~22 s, app/UI behavior
cargo nextest run --locked --cargo-profile ci -p mt-core --features model-transport,test-support   # core behavior
uv run --locked --project .harness .harness/mt.py check ci   # the PR gate
```

`cargo nextest` is the parallel runner CI uses for both crates; install it once
with `cargo install cargo-nextest --locked`. `--test suite` is the mt-app
default: `autotests = false` keeps Cargo from building each `tests/*.rs` file
as its own executable, where a library change would relink all of them and
Windows Defender would scan each new executable on first open; `suite` links
the same files once. Nextest gives every test its own process; the tests that
own the process environment hold one process-wide lock (`mt_app::test_env::lock`)
as well, so the binary stays correct under a threaded runner.
`cargo test` remains the only one of the two that runs doctests, but both
workspace libraries set `doctest = false` and no gate pays for the zero-test
`--doc` compile. `check fast` reads the workspace manifests and fails when a
library enables doctests, so a new doctest has to arrive with the gate step that
runs it.

For comparison, a code pull request spends roughly 15-18 minutes in CI and a
documentation-only one about 2-3. `.githooks/pre-push` is an opt-in guard for the
cheap failures; enable it per clone with `git config core.hooksPath .githooks`.
It runs `check fast` only, and the push can still be forced with `--no-verify`.

The verification layering, invariant ownership and rules for adding tests live
in [validation](verification.md). In short: current product/tooling contracts run
in parallel shards in `check fast`; native harness unit tests moved to
`check native`; large-document timing probes are opt-in and are not a PR gate.
The Goal 23 size and coupling measures have one command: `uv run --locked --project .harness .harness/mt.py arch-metrics` prints them as JSON — the oversized files, the `state`→`ui` references, the test-only features derived from the crate manifests, and the total production Rust lines — and exits non-zero while a `state/` or `ui/` file exceeds 1500 production lines or `state` uses `crate::ui::` outside `ui::motion`.

Focused examples (replace the filter with the behavior being changed):

```sh
cargo test --locked --profile ci -p mt-core review
cargo test --locked --profile ci -p mt-core --features model-transport review::provider
cargo nextest run --locked --cargo-profile ci -p mt-app --lib --bins --test suite review
uv run --locked --project .harness python -m unittest discover \
    -s .harness/tests -t .harness -p test_checks.py
```

The `ci` profile inherits release optimization and assertion behavior but turns
off LTO and uses 16 codegen units. This avoids paying distribution-size link
costs on every PR. It is not an artifact-size or runtime-performance baseline.
`check full` runs production release validation directly, without first
rebuilding a second test profile.

The default performance integration test keeps fast 10K-line guards and
serializes its timing cases. The 100K-line parse, superlinear-overhead and
background-parse-duration probes are `#[ignore]`d; run them explicitly with
`cargo test --profile release -p mt-core --test performance -- --ignored`.
Wall-clock thresholds are measurements for a release/milestone checkpoint, not
per-PR correctness gates.
The release privacy scan takes its executable path from Cargo's build artifact
messages, including custom target directories and target triples; it never falls
back to a potentially stale `target/release/markturbo` binary.

## Keep the test boundary honest

Prefer these layers in order: pure domain/state tests, `nsh_testing::Headless`
interaction tests, then real Windows automation. A headless test can dispatch
keyboard/pointer events and check component state/focus/layout; it cannot prove
Windows IME composition, the OS clipboard, native dialogs, WebView2 focus or
DPAPI/session behavior. Keep native coverage for those boundaries.

Test processes that redirect the app's data root with `MARKTURBO_DATA_DIR` also
set `MARKTURBO_TEST_LOCK_NAMESPACE` to a per-process value; when it is set, the
settings and usage write lock becomes
`Local\markturbo-settings-write-test-<value>` instead of the production
`Global\` mutex, so parallel test processes never contend with each other or
with an installed app. It is test isolation only, not a user setting, and an
invalid value fails those writes closed.

`nsh-engine` and `nsh-testing` are dev-dependencies. A headless test starts the
real app (`Headless::start`), finds controls by `testID`, text or accessibility
label, presses/types/scrolls, and reads the text and state on screen. The shell
regression is `crates/mt-app/tests/shell.rs`; for example:

```sh
cargo test --locked -p mt-app --test suite shell::
```

It opens a real Markdown fixture through `MARKTURBO_OPEN`, waits for the source
editor and native preview, types into the editor, saves, and checks the file.
First-use interaction tests and Welcome's recent-target behavior remain to be
ported; the old GPUI Kit fixtures are not part of the nsh app.
custom identified elements can use `TestSupportExt::test_support()` (inert in
production). Prefer IDs over coordinates and import test types explicitly to
avoid glob-importing Kit's `test` macro over Rust's built-in `#[test]`.

`.harness/mt.py check fast` runs the explicit current-tooling manifest as
deterministically partitioned subprocess shards. It includes CLI/privacy,
evaluation, performance-fixture and recovery-capacity contracts. Native
acceptance harness unit tests moved to `.harness/mt.py check native`; run that
only when changing the harness. Neither tier launches the app or a Windows UIA
session. Real desktop automation runs through `.harness/mt.py accept all` (every
goal in one session, one evidence file per goal; see
[verification](verification.md#running-native-acceptance)) with a final
executable hash and full required case sets; `accept goal-0N` diagnoses one
goal, and `--case` is a diagnostic run, not acceptance.

These helpers test events, state, focus and layout, not rendered pixels. Do not
add screenshot/foreground automation for ordinary state changes, or replace
all native/source assertions in one sweep. Keep integrated native acceptance
for the OS boundaries above and visual review for actual appearance changes.

Consult the test result for the relevant revision and environment. A failed
lint/test/build is not environmental merely because a GUI was unavailable.
After a repair, rerun the failed test plus its affected suite; avoid rebuilding
unrelated profiles or redoing manual acceptance without a changed dependency.

## Release artifact

Build and check the Windows installer only through the release tooling:

```sh
uv run --locked --project .harness .harness/mt.py release versions --tag v0.1.4-alpha.2
uv run --locked --project .harness .harness/mt.py release package --out dist --no-sign
uv run --locked --project .harness .harness/mt.py release package --out dist --self-signed
uv run --locked --project .harness .harness/mt.py release verify --manifest dist/release.json
```

`release versions` requires `Cargo.toml`, `crates/mt-app/nsh.json` and the
release tag to name one version. `release package` runs
`cargo build --release --locked -p mt-app --bin markturbo`, so the shipped
executable uses the root `Cargo.lock`, the vendored `ratex-parser` patch and
the root release profile; it does not use `nsh package`, whose generated runner
is a separate Cargo workspace that bypasses all three. It stages the binary as
`MarkTurbo.exe`, writes the application icon into it as icon group resource 1
(which nsh loads for the window and taskbar) before signing and reads it back,
fails when the executable does not carry the workspace version or embed every
required KaTeX face or bundled sample entry, stages the project license and
third-party notices, compiles `installer/markturbo.iss` with Inno Setup, and
writes the SHA-256 sidecar and `release.json`. Signing reads
`MARKTURBO_SIGN_PFX` and `MARKTURBO_SIGN_PASSWORD`. The release workflow
requires a signature for a stable tag only when the signing secrets are
configured; otherwise the release ships unsigned and its page says so.
`release verify` rechecks the checksum, manifest inventory and signing policy.
An `authenticode` manifest also requires Windows SDK `signtool verify /pa`
to validate the signature digest and Windows certificate trust; verification
fails if the verifier is unavailable or rejects the signature. A PE certificate
header alone is not proof of signing. The publish-release job runs on Windows
to perform the same trust check after downloading the artifact, and refuses
to replace assets of an already published release.

`--self-signed` builds a test-only Authenticode signature from a throwaway
code-signing certificate and publishes the matching `.cer`. The workflow
dispatch input `self_signed` selects the same path for a prerelease. Windows
does not trust that certificate by default, so the result is labeled
`self-signed`, is never accepted as a stable publication signature, and
`--require-signature` rejects it.

The packaging commands run on Windows and require Cargo and Inno Setup 6
(`ISCC.exe`), not the `nsh` CLI; the release workflow installs the pinned Inno
Setup version before running them.

`check full` does not build the installer, and the release workflow does not
run it: tests and Clippy gate the pull requests that reach the default branch.
The release workflow runs `check fast`, which includes the formatting check,
then packages the tagged revision (building and privacy-scanning the release
binary), smoke-tests install and uninstall, and publishes the release. There is
no draft or manual approval step: a pushed tag
that passes these checks is public.

## On-demand acceptance executable

`.github/workflows/acceptance-exe.yml` builds the raw Cargo release-profile
`markturbo.exe` on a `windows-2025` runner for native acceptance without
publishing anything: it creates no release, tag or asset, and uploads only the
executable and its `SHA256SUMS.txt` as a workflow artifact. The artifact is for
acceptance of reviewed commits only; the run rejects `refs/pull/*` refs.

```sh
gh workflow run acceptance-exe.yml -f ref=<branch-or-sha>
gh run download <id> -n markturbo-exe-<short-sha> -D <dir>
uv run --locked --project .harness .harness/mt.py accept all \
    --exe "<dir>/markturbo.exe" --expect-exe-sha256 <sha256>
```

The summary of the run and the downloaded `SHA256SUMS.txt` record the requested
ref (or the dispatched commit), the resolved commit, the executable name, its
size and its SHA-256. Without `-f ref` the run builds the commit that dispatched
it.

This artifact is the raw Cargo binary. The installer's executable also gets icon
resources and, when configured, a signature
(`.harness/markturbo_tools/release.py`), so its bytes differ; the acceptance hash
is not the shipped file's hash.

## Implementation and acceptance are separate

Use two fields in the existing PR or goal report, not a new tracking system:

- **Implementation:** in progress / implemented; link code and automated checks.
- **Acceptance:** passed / pending / failed; name the exact workflow, remaining
  evidence, reason and next eligible checkpoint (normally the integrated
  milestone or Goal 10). Include the build hash for native evidence.

Missing Windows desktop access, an unconfigured test endpoint, a pending
usability session or uncollected owner scoring is pending evidence. It does not
prevent independent work or merging an implementation with passing required CI
and explicit limitations. It does prevent claiming that goal fully accepted or
shipping the capability as public-quality. A known behavioral failure is
**failed**, not an environmental skip, and blocks delivery that depends on it.

Proceed to a later goal only where its required implementation contracts are
established. For example, Goal 07's deterministic diff/undo work may proceed
against validated Review fixtures while Goal 06 owner scoring is pending; do
not claim integrated acceptance until that scoring passes. If scoring actually
fails, fix the Review problem before accepting dependent behavior. Unknown or
changing product semantics still require a decision.

Do not infer acceptance from `docs/goals/archive/`. In particular,
`docs/goal-03-completion.md` records both a `WELCOME_DID_NOT_CLOSE` failure and a
later foreground-access block, with no final-hash PASS. Investigate the behavior
failure at the next first-use checkpoint; do not relabel it as only an
environment issue or let the folder location erase it. Historical evidence must
not be edited into a passing result.

## Keep native work bounded

- Prefer the existing harness. Its `--case` option is useful for debugging a
  changed workflow, but intentionally cannot produce full acceptance PASS.
  `--keep-going` reports every failing case of a run instead of the first.
- For ordinary UI changes, a short manual check of the changed state is enough
  for development feedback. Record what was actually observed; it does not
  replace automated safety invariants or full milestone evidence.
- Run full native suites once per integrated candidate, not per small task.
  Recheck only affected behavior after a fix while iterating; final acceptance
  remains bound to the final binary hash, never an earlier artifact.
- On a foreground/session/environment block, make at most one retry after a
  concrete corrective action. With no eligible desktop, record the command and
  reason and continue independent work. Do not loop on focus tricks, reboot the
  user's machine or redesign the harness just to finish a feature task.
- A failed behavior assertion needs diagnosis, not a retry-until-green loop.
  Do not mute the failure, weaken thresholds or change PASS/FAIL/BLOCKED codes.
- Add native automation only for a recurrent high-risk defect or release
  workflow that cannot be checked reliably below the GUI. Do not create a new
  per-goal harness, screenshot framework, evidence schema or benchmark apparatus
  by default. Reuse the shared native runtime and content-free evidence rules.

Goal 09 owns the broad visual/usability matrix. Goals 10 and 11 were archived on
2026-11-14 as deferred, not accepted, so final clean-machine integration,
public-quality release evidence and recurring value currently have no active
goal; the renewal entry in [TODO.md](TODO.md) carries the prerequisites until a
future release-renewal goal is authorized. These remain different questions
from whether an implementation PR can merge.

## Dependency maintenance

Prefer a small, reviewed compatible update over a workspace-wide `cargo update`.
Keep Cargo.lock and .harness/uv.lock in the PR and use locked installs in CI.
Update the nsh/runtime/WebView group coherently. Track the latest nsh release:
nsh ships features and fixes quickly, so upgrade every nsh crate and the nsh
CLI together to the newest version promptly instead of holding an older pin;
the crates and the CLI must always match. Preserve the platform features
(including Linux `webview`) and the RaTeX allocation clamp. Inspect upstream changes before major
updates, then test affected behavior. Ordinary tooling updates do not require
GUI acceptance. Native stack upgrades require targeted Windows smoke at the
integration checkpoint. See [the dependency review](dependency-review.md).
