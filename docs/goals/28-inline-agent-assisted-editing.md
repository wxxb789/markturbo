# Goal 28 — Inline Agent-Assisted Editing via Local Coding Agent CLI

Status: ready

**Prerequisite:** [Goal 27](27-direct-manual-editing-and-safe-save.md) accepted (reliable in-place editing, selection coordinates, per-tab Undo/Redo, dirty tracking, and atomic safe save in place).

**Contract Amendment:** **Satisfied** — the owner-approved narrow contract amendment to [`PRODUCT.md`](../../PRODUCT.md) (Local-First And Model-Data Policy, Explicit Non-Goals, and 2026-12-15 Approval Record) and [`docs/architecture.md`](../architecture.md) (one-use authorization & local read-only CLI adapter boundary) is committed alongside this refinement.

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

When reviewing an instruction file (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`)
or a Skill (`SKILL.md` / `references/*`), developers frequently want to select
a single verbose or ambiguous paragraph or section and ask their local coding
agent (starting with a built-in verified read-only adapter for the `pi` coding
agent CLI) to rewrite, tighten, clarify, or translate just that selection —
then inspect the exact inline diff and accept or reject it before anything
touches the file.

MarkTurbo already owns the core building blocks for safe model-proposed edits:
`SourceSelection` UTF-16→byte-range mapping (`state/editor_bridge.rs`),
`RevisionProposal` / `RevisionHunk` validation (`mt-core::review::revision`),
`RevisionLedger` (`state/revision_ledger.rs` — tracking live byte ranges,
refusing stale writes if the user edited the touched span, and supporting exact
undo/reject), `mt-core::text_diff`, the Afterglow consent card
(`ui/consent.rs` + `state/manifest.rs`), and cold-struck / hot-proposed inline
diff decorations (`ui/revision.rs`, `ui/glow.rs`).

After this goal ships, a developer can:

1. **Select any non-empty paragraph or section and invoke an inline agent edit**
   with a quick action (`Tighten`, `Rewrite`, `Translate`) or brief custom
   instruction (selection-only by default, with an optional disclosed toggle
   for bounded enclosing-section read-only context).
2. **Approve one-use scope disclosure and execute a built-in, pre-launch
   verified, read-only local CLI adapter** (starting with `pi` strictly in
   non-interactive stdin → stdout print mode with all tools, extensions, MCP,
   skills, prompt templates, themes, context-file discovery, and session writes
   disabled) inside an isolated empty per-invocation temporary working
   directory.
3. **Inspect the exact inline diff and explicitly Accept or Reject** —
   accepting replaces only the validated selected byte range in memory
   (dirtying the buffer without auto-saving, fully reversible via Undo);
   rejecting or pressing `Escape` leaves the document byte-identical.

## Scope & Contracts

### 1. Narrow Adapter Seam & Built-In `pi` Profile (`mt-core`)

- Define a vendor-neutral `AgentEditAdapter` boundary in `mt-core` (e.g.
  `mt-core::agent_edit`) with structured request/response types:
  - frozen `SourceSnapshot`, selected `ByteRange`, exact selected source bytes,
    optional bounded read-only surrounding context (default: **selection-only**;
    opt-in bounded enclosing section/neighboring block context disclosed by
    exact byte count), action kind (`Tighten`, `Rewrite`, `Translate`,
    `Custom`) + short user instruction;
  - returned replacement UTF-8 text (plus optional structured diagnostics).
- **Built-in verified read-only adapters only — arbitrary custom executables
  strictly out of scope:**
  - Do **not** accept arbitrary user-specified executables or free-form argv
    templates. Only built-in adapter profiles defined in `mt-core` are
    admissible.
  - Ship the built-in `pi` adapter profile with **mandatory, hard-coded,
    non-overridable read-only flags** verified against `pi` CLI (`>= 1.10.0`):
    - `--print` (non-interactive print mode, process prompt and exit)
    - `--mode text` (plain stdout text output)
    - `--no-session` (ephemeral; do not write session files)
    - `--no-tools` (disable all built-in and extension tools)
    - `--no-extensions` (disable extension discovery and loading)
    - `--no-mcp` (disable MCP server connections and MCP tools)
    - `--no-skills` (disable skill discovery and loading)
    - `--no-prompt-templates` (disable prompt template loading)
    - `--no-themes` (disable theme discovery)
    - `--no-context-files` (disable `AGENTS.md`/`CLAUDE.md` discovery)
    - `--no-approve` (ignore any project-local trust files)
    - `--offline` is **not** set (the CLI may contact its configured LLM), and
      any argv construction missing the profile's mandatory tool-disabling
      flag set is **refused before spawn** by an invariant guard.
  - Transmit the prompt + selected source bytes **strictly via stdin** (zero
    source text, prompt text, workspace paths, file paths, or secrets in argv).
    Parse the replacement text from captured stdout using a strict, explicit
    framing/extraction contract so empty or malformed stdout fails closed
    without touching the buffer.

### 2. Pre-Launch Trusted Binary Identity Verification & Subprocess Isolation (`mt-core`)

Every invocation must pass **all** gates below before `Command::spawn` (fail
closed with a structured, content-free diagnostic if any gate fails):

1. **Canonical absolute path & executable-kind gate:**
   - Resolve the candidate binary to a canonical absolute regular-file path
     (`fs::canonicalize` + metadata check; reject relative, missing,
     directory, or non-executable paths).
   - **Refuse shell shims and shell interpreters unconditionally** (case-
     insensitive filename/extension check on both raw and canonical paths):
     `.cmd`, `.bat`, `.ps1`, `.vbs`, `.js`, `.wsf`, `cmd`, `cmd.exe`,
     `powershell`, `powershell.exe`, `pwsh`, `pwsh.exe`, `sh`, `bash`, `zsh`,
     `fish`, `dash`, `wsl`, `wsl.exe`.
2. **Pre-launch trusted binary identity verification (Owner-locked gate):**
   - Before spawning the edit request, verify the canonical binary's identity
     against an explicit trust policy (deterministic and testable in `mt-core`):
     - **Option A — Pinned SHA-256 digest trust** (supported in config/policy
       and first-class for hermetic tests): compute the SHA-256 digest of the
       canonical binary bytes (opening the file directly and verifying digest
       match against a user-pinned or policy-pinned expected SHA-256; any
       mismatch or tampered binary is refused before spawn).
     - **Option B — Verified trusted install-location + version/help identity
       probe** (for default local `pi` installs when no manual SHA-256 pin is
       set):
       - canonical path must reside under an allowlisted per-user or system
         install root (e.g. Windows `%LOCALAPPDATA%\mise\installs\pi\...`,
         `%USERPROFILE%\.local\bin\...`, `%APPDATA%\npm\...` native binary,
         `Program Files`, or equivalent POSIX `/usr/local/bin`, `/opt/homebrew`,
         `~/.local/bin`, `~/.mise/installs/pi`, never inside the user's open
         workspace repository or `$TEMP` unless explicitly injected via a
         test trust policy);
       - run a bounded, short-timeout (`<= 5 s`), isolated-`current_dir`,
         direct-argv identity probe (`--version` and `--help`) confirming the
         binary reports a supported `pi` semver (`>= 1.10.0`) **and** advertises
         every mandatory tool-disabling flag (`--print`, `--no-tools`,
         `--no-extensions`, `--no-mcp`, `--no-context-files`, `--no-session`);
         refuse any binary that fails version/flag verification, times out, or
         cannot prove read-only flag support.
   - Note: an executable located inside the opened workspace tree is **always
     refused** by the default production trust policy (prevents repository-
     planted trojan `pi.exe` hijacking).
3. **Isolated empty per-invocation working directory:**
   - Create a fresh, empty per-invocation scratch directory under OS `$TEMP`
     (`tempfile::tempdir()`), set `Command::current_dir(temp_dir.path())`, and
     clean it up on drop. Never use the user's workspace root or open
     document's directory. Pass **no** workspace paths or file paths in argv or
     stdin.
4. **Direct argv + sanitized environment:**
   - Spawn directly via `std::process::Command::new(canonical_path)` with an
     explicit argv vector (zero shell interpolation).
   - Sanitize child environment: strip MarkTurbo-internal overrides
     (`MARKTURBO_*`) and avoid injecting MarkTurbo's own HTTP model-vault
     credentials into the CLI process.
5. **Hard resource & lifecycle bounds:**
   - Enforce an explicit wall-clock timeout (e.g. default 120 s, configurable
     in `mt-core` for deterministic short-timeout tests).
   - Enforce hard **stdout** and **stderr** byte caps (e.g. 2 MiB stdout /
     256 KiB stderr, configurable in `mt-core` for tests): read streams
     incrementally and **abort + kill the process tree immediately** once a cap
     is exceeded (never buffer unbounded output).
   - **Process-tree termination:**
     - On Windows: launch with `CREATE_NO_WINDOW` (`0x0800_0000`) so no console
       window flashes, assign the child to a Windows **Job Object** with
       `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` (and terminate the job explicitly
       on cancel/timeout/cap overflow so grandchildren cannot survive).
     - On Unix (Linux/macOS CI compatibility): place the child in its own
       process group (`setsid` / `setpgid`) and send `SIGKILL` to the negative
       process-group ID on cancel/timeout/cap overflow.
6. **Post-run source-integrity & disk-stamp check (defense-in-depth):**
   - MarkTurbo never writes to disk automatically. Before presenting or
     applying a proposed replacement, re-verify the tab's `SourceSnapshot`
     (exact revision + unchanged selected bytes) **and** re-check the open
     file's `FileStamp` on disk (`mt-core::document::io`); if the buffer
     changed or the file was modified externally during the run, refuse
     automatic application and raise the conflict banner / stale notice.

### 3. Validated Selection Diff, Consent & Inline Review UI (`mt-app`)

- **One-use consent (`ui/consent.rs` + `state/manifest.rs`):**
  - Every inline agent edit requires explicit **one-use authorization** through
    the existing Afterglow hold-to-send consent card (`ConsentCapability` /
    `RequestAuthorization`). Zero silent per-session trust bypasses.
  - Disclose on the consent card:
    - verified canonical executable path (and digest/version summary);
    - built-in adapter profile (`pi` read-only) and its mandatory
      tool-disabling argv flags;
    - exact selected byte count (plus any opted-in bounded context byte count);
    - explicit notice that the local CLI may forward the disclosed bytes to a
      remote LLM.
  - Invoking with an empty selection or a missing/refused CLI displays a clear,
    content-free status diagnostic without opening the consent card or spawning
    any process.
- **Inline diff & Accept/Reject (`ui/revision.rs`, `ui/glow.rs`, `state/revision_ledger.rs`):**
  - Validate the returned replacement against the frozen `SourceSnapshot` and
    selected `ByteRange`, generating a selection-scoped proposal anchored to
    exact bytes (reusing `mt-core::text_diff` / `RevisionProposal` +
    `RevisionLedger` or an equivalent byte-checked single-span ledger).
  - Render inline diff decorations using Afterglow tokens (`ui::tokens`,
    `ui::motion`, `motion::Heat` for agent-proposed text: cold-struck removed
    text + hot proposed replacement) with accessible `Accept` and `Reject`
    controls (stable `.test_id(..)` + keyboard shortcuts).
  - **Accept:** replaces **only** the exact selected byte range in memory,
    preserves all surrounding bytes verbatim, marks the tab dirty without
    auto-saving to disk, and records cleanly in Goal 27's per-tab Undo/Redo
    stack.
  - **Reject:** leaves the buffer byte-identical and clean.
- **Cancellation & Escape layering (`state/layer.rs`, `state/request.rs`):**
  - Track the in-flight CLI run in a `RequestSlot` bound to `(tab_id,
    SourceSnapshot)`.
  - Register inline-agent consent, in-flight wait, and active inline diff in
    `state/layer.rs`'s `LAYERS` stack: pressing `Escape` mid-flight cancels the
    request, kills the child process tree immediately, and discards any late
    output.
- **Architecture & size invariants:**
  - Keep every new/modified hand-written source and test file `<= 999 LOC`,
    `mt.py arch-metrics` clean (`oversized_files: []`,
    `state_to_ui_refs: []`), `mt-core` UI-free, and zero document content or
    secrets in error strings/logs.
- **Non-goals for Goal 28:** arbitrary custom user executables, free-form CLI
  templates, whole-repo agent prompts, shell/file-tool execution, silent
  session trust bypasses, multi-turn chat, automatic disk saves, or
  live-desktop visual/motion capture (Goal 29).
- **Reversible defaults:** Stop and report at once only if an irreversible or
  out-of-bounds decision arises. Otherwise take and report clean, reversible
  defaults (such as quick-action prompt templates, invocation shortcut chord
  chosen to avoid conflicts in `ROOM_KEYS`, default context-window byte cap,
  and stdin framing delimiter).

## Basis for Acceptance (Done when)

Every item below is verified headlessly during the run with zero real LLM calls
and zero network access, using deterministic compiled stub executables, and the
final report pairs each item with its exact command and result:

1. **Core adapter, binary-trust & subprocess-isolation tests pass (`mt-core`):**
   - **Positive path:** Deterministic compiled test stub (authorized via
     explicit test trust policy / pinned SHA-256) proves:
     - stdin-only payload delivery (zero source bytes or prompt bytes in argv);
     - mandatory read-only flags present in argv;
     - isolated empty temp `current_dir` distinct from the workspace root;
     - `MARKTURBO_*` env vars stripped;
     - exact replacement text extracted from stdout with clean exit handling.
   - **Mandatory negative / denial / refusal tests (all fail closed before
     spawn or abort cleanly with content-free diagnostics):**
     - refuses any invocation missing a mandatory tool-disabling flag or
       attempting an out-of-scope custom executable;
     - refuses an untrusted, tampered (SHA-256 mismatch), workspace-planted,
       or failed-identity-probe binary before spawning;
     - refuses `.cmd`, `.bat`, `.ps1` shims and shell interpreters (`cmd.exe`,
       `powershell.exe`, `pwsh`, `sh`, `bash`) before spawning;
     - refuses missing, relative, directory, or non-executable paths;
     - enforces wall-clock timeout and terminates the full child process tree
       (proven with a stub that spawns a sleeping grandchild process and
       verifying neither child nor grandchild survives termination);
     - aborts and kills the process tree immediately on stdout byte-cap
       overflow and on stderr byte-cap overflow without unbounded buffering;
     - handles non-zero exit status, malformed/empty stdout, and invalid UTF-8
       cleanly without mutating source or leaking source bytes into error
       messages/logs;
     - rejects proposal application when `SourceSnapshot` changed or when the
       backing file's `FileStamp` changed externally on disk during the run.
2. **Headless inline agent-edit UI, consent & cancellation tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests (selecting controls via stable `.test_id(..)`
     and accessible labels, backed by deterministic stub binary) prove:
     - invoking with an empty selection or a denied/unconfigured CLI shows a
       clear content-free diagnostic without opening consent or spawning a
       process;
     - invoking on a non-empty selection opens `ui/consent.rs` disclosing the
       verified canonical binary path, built-in `pi` profile + mandatory
       tool-disabling argv flags, exact selected byte count (and context bytes
       when enabled), and remote-LLM forwarding notice; cancelling consent
       spawns zero processes and leaves the buffer untouched;
     - approving one-use consent runs the stub and renders the inline diff
       (cold-struck removed text + hot proposed replacement); a second run
       requires fresh one-use consent (no silent session trust bypass);
     - `Accept` replaces **only** the selected byte range, preserves
       surrounding bytes verbatim, marks the tab dirty without writing to disk,
       and supports exact `Mod+Z` Undo (integrating with Goal 27's per-tab
       Undo/Redo);
     - `Reject` leaves the buffer byte-identical and clean (`dirty == false`);
     - editing the selected range (or modifying the file on disk) while the
       stub is blocked refuses application cleanly with a stale/conflict
       notice;
     - pressing `Escape` mid-flight cancels the request, terminates the stub
       process tree, and discards any late output.
3. **Workspace & architecture gates pass:**
   - `uv run --locked --project .harness .harness/mt.py check ci` exits `0`
     (`GATE: PASS`), including
     `ui::motion::tests::ui_durations_and_beziers_are_tokenized`.
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` exits `0`
     with empty `oversized_files` and `state_to_ui_refs`.
   - Explicit physical line-count check over all added and modified
     hand-written source and test files confirms every file is `<= 999 LOC`.
   - `docs/architecture.md` slice map stays accurate for any added/updated
     agent-edit modules.
4. **Deferred live-desktop verification recorded, not faked:**
   - Live-desktop visual/motion checks (and optional live `pi` end-to-end
     desktop smoke) on Windows 11 x64 are recorded as pending for Goal 29,
     never claimed from headless stub runs.
