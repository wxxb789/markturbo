# Goal 28 — Inline Agent-Assisted Editing via Local Coding Agent CLI

Status: provisional — refine before activation

**Prerequisite:** [Goal 27](27-direct-manual-editing-and-safe-save.md) accepted (reliable in-place editing, selection coordinates, dirty/undo tracking, and atomic safe save in place).

**Contract Amendment Prerequisite (blocking before activation):** This goal is
**not** pre-authorized by the current Product Contract. Before Goal 28 may be
activated (`Status: ready`), an owner-approved amendment to
`PRODUCT.md:101-115` (Local-First And Model-Data Policy — outbound operations
and disclosure scope), `PRODUCT.md:275-283` (Explicit Non-Goals — "running
prompts or acting as a coding agent"), and `docs/architecture.md:960`
(one-use authorization per outbound request) must be committed to `main`.

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

When reviewing an instruction file (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`)
or a Skill (`SKILL.md` / `references/*`), developers frequently want to select
a single verbose or ambiguous paragraph or section and ask their local coding
agent (starting with a built-in verified adapter for the `pi` coding agent CLI)
to rewrite, tighten, clarify, or translate just that selection — then inspect
the exact inline diff and accept or reject it before anything touches the file.

MarkTurbo already owns the core building blocks for safe model-proposed edits:
`SourceSelection` UTF-16→byte-range mapping (`state/editor_bridge.rs`),
`RevisionProposal` / `RevisionHunk` validation (`mt-core::review::revision`),
`RevisionLedger` (`state/revision_ledger.rs` — which tracks live byte ranges,
refuses stale writes if the user edited the touched span, and supports exact
undo/reject), the Afterglow consent card (`ui/consent.rs`), and cold-struck /
hot-proposed inline diff decorations (`ui/revision.rs`, `ui/glow.rs`).

What does not exist yet is a **built-in read-only local coding agent CLI
adapter** that takes an explicitly selected byte range plus a short user
instruction (rewrite / tighten / translate / custom prompt), invokes a verified
local CLI strictly stdin → stdout with all file/shell tools disabled, parses
the proposed replacement into a validated selection-scoped diff, and lets the
user accept or reject it inline.

After this goal ships, a developer can:

1. **Select any paragraph or section and invoke an inline agent edit** with a
   quick action (e.g. Tighten, Rewrite, Translate) or brief custom instruction.
2. **See explicit scope disclosure and run a built-in verified local CLI
   adapter** (starting with `pi` configured strictly in non-interactive,
   tool-disabled stdin → stdout mode) in a bounded, cancellable, non-blocking
   subprocess isolated from the workspace directory.
3. **Review the exact inline diff and explicitly Accept or Reject** — accepting
   applies only the validated replacement to the exact selected span (dirtying
   the buffer without auto-saving, fully undoable); rejecting or pressing
   `Escape` leaves the document byte-identical.

## Intended Scope & Invariants

- **Enforceable local agent CLI adapter & isolation boundary (`mt-core`):**
  - Define a narrow, vendor-neutral `AgentEditAdapter` boundary in `mt-core`
    with structured request/response types: selected source bytes, surrounding
    non-editable context window (explicitly bounded and disclosed), user
    instruction/action kind, and returned replacement text (plus optional
    rationale/diagnostics).
  - **Built-in verified read-only adapters only (arbitrary custom user binaries
    explicitly out of scope):**
    - Goal 28 does **not** allow arbitrary user-configured executables or
      free-form argument templates. Arbitrary local binaries cannot be made
      read-only without a proven OS-level sandbox (e.g. Windows AppContainer /
      restricted-token sandbox), so custom arbitrary commands remain explicitly
      excluded from Goal 28 unless an enforceable OS sandbox is designed,
      implemented, and verified before activation.
    - Ship only built-in adapter profile(s) with **hard-coded, verified
      tool-disabling / print-only flags** (starting with `pi` invoked strictly
      stdin → stdout with all file/shell tools disabled); mandatory
      tool-disable flags can never be stripped or overridden.
    - **Enforceable executable trust / isolation required before activation:**
      Do **not** accept an arbitrary user-specified executable path for a
      built-in profile without enforceable trust or isolation. Before Goal 28
      may activate (`Status: ready`), the built-in adapter must enforce either
      **pre-launch trusted binary identity verification** (e.g. pinned binary
      digest / publisher signature / verified install-location and version
      identity check for the built-in profile, rejecting any tampered or
      substituted binary) **or** an **enforceable OS-level read-only sandbox**
      (e.g. Windows AppContainer / restricted-token sandbox preventing
      workspace writes regardless of executable identity). In all cases,
      resolve to an absolute canonical path and refuse `.cmd`/`.bat`/`.ps1`
      shell shims, shell interpreters (`sh`/`bash`/`cmd.exe`/`powershell.exe`),
      and any profile/configuration missing its mandatory tool-disable flags.
    - **Empty temporary working directory:** Spawn every agent CLI subprocess
      with `current_dir` set to an empty, isolated per-invocation scratch
      directory under OS temp (never the user's workspace root or the open
      document's directory) and pass **no** workspace paths or file paths in
      argv or stdin unless explicitly disclosed.
    - **Direct argv invocation + sanitized environment:** Invoke `Command`
      directly with an explicit argv vector (zero shell interpolation). Never
      pass document bytes, prompt text, or secrets in argv; transmit only the
      disclosed request payload over **stdin**. Strip MarkTurbo-internal
      environment overrides and avoid leaking unrelated credentials.
    - **Hard resource & lifecycle bounds:** Enforce an explicit wall-clock
      timeout, bounded stdout and stderr byte caps (aborting and killing the
      process group as soon as a cap is exceeded rather than buffering
      unbounded output), process-group / Windows Job Object tree termination on
      cancel or timeout, and Windows `CREATE_NO_WINDOW` so no console window
      flashes.
    - **Post-run source-integrity check (defense-in-depth detection, not
      prevention):** MarkTurbo alone proposes edits from captured stdout and
      never writes to disk automatically; before offering Apply, re-verify the
      tab's `SourceSnapshot` and disk stamp so any unexpected external
      modification to the open file immediately raises the conflict banner and
      refuses automatic application. This post-hoc check detects unexpected
      disk changes after the fact; it does not substitute for preventing
      writes via tool-disabled built-in adapters and an isolated empty working
      directory.
- **Validated selection diff & ledger integration (`mt-core` + `mt-app`):**
  - Validate the adapter's returned replacement against the frozen
    `SourceSnapshot` and selected `ByteRange`, producing a local diff/proposal
    (reusing `mt-core::text_diff` and/or `RevisionProposal` + `RevisionLedger`)
    so every hunk is anchored to exact bytes.
  - If the user edits the selected span while the agent CLI is running, refuse
    automatic application cleanly with a clear status notice and never corrupt
    the buffer.
- **Consent, inline review UI, and cancellation (`mt-app`):**
  - Preserve **per-invocation one-use consent** (`PRODUCT.md:101-115` and
    `docs/architecture.md:960`): every CLI invocation requires an explicit
    one-use authorization through the consent card disclosing the resolved
    executable path, the built-in adapter profile and its mandatory
    tool-disabled argv flags,
    the selected byte count (and any disclosed context bytes), and that the
    local CLI may forward content to a remote LLM. Do **not** add silent
    per-session trust bypasses unless explicitly authorized in the
    `PRODUCT.md` / `docs/architecture.md` amendment.
  - Show the inline diff in the reading/editor surface using existing Afterglow
    tokens (`ui::tokens`, `ui::motion`, `motion::Heat` for agent-proposed text;
    cold-struck removed text + hot proposed text) with explicit `Accept` /
    `Reject` controls and keyboard shortcuts.
  - Support in-flight cancellation via `Escape` (registered in `state/layer.rs`
    and tracked via `RequestSlot` / `TicketSlot`), terminating the child
    process and dropping any late output.
  - Accepting updates the active tab buffer in memory (reversible via Undo) and
    never auto-saves to disk.
- **Architecture & size:**
  - Keep every modified/new file `<= 999 LOC`, `mt.py arch-metrics` clean, and
    `mt-core` UI-free.

## Unresolved Choices — Refine Before Activation

Before flipping `Status:` to `ready`, settle these outcome choices (with
recommended defaults noted):

1. **Blocking contract amendment (`PRODUCT.md` & `docs/architecture.md`):**
   Land an owner-approved amendment covering `PRODUCT.md:101-115` (outbound
   disclosure policy for local CLI adapters), `PRODUCT.md:275-283` (narrowing
   the "running prompts or acting as a coding agent" non-goal to permit
   selection-scoped text-transformation CLI invocation with explicit inline
   diff approval), and `docs/architecture.md:960` (confirming one-use
   authorization applies to every local CLI run). Goal 28 cannot activate
   before this amendment merges.
2. **Exact `pi` CLI invocation contract, tool-disabling flags & binary trust
   boundary:** Verify the exact non-interactive flags for `pi` (and its
   minimum supported version / flag-support check) that strictly disable all
   tool use and filesystem/shell access in stdin → stdout print-only mode,
   plus its exact stdout schema, **and** lock the enforceable execution gate
   required before activation: either pre-launch trusted binary identity
   verification (pinned digest / publisher signature / verified install
   identity) or an enforceable OS-level read-only sandbox. Arbitrary
   user-specified executable paths and custom commands remain refused without
   that trust or sandbox boundary.
3. **Context window around selection:** Whether to send strictly the selected
   bytes only, or optionally include the enclosing heading/paragraph neighbors
   as read-only context (disclosed in the consent manifest). *(Recommended
   default: selection-only by default, with optional toggle for enclosing
   section context.)*

## Provisional Basis for Acceptance

Once refined to `ready` (after the prerequisite `PRODUCT.md` /
`docs/architecture.md` amendment lands), completion will be verified headlessly
with zero human intervention using deterministic mock/stub CLI binaries (zero
real LLM calls, zero network access):

1. **`mt-core` adapter, isolation & negative/denial tests:**
   - **Positive path:** Deterministic stub executable proves stdin payload
     delivery (zero source text or prompt bytes in argv), isolated empty temp
     `current_dir` (not the workspace directory), exact stdout replacement
     extraction, and clean exit handling.
   - **Negative / denial / refusal cases:**
     - Refuses any adapter invocation whose argv lacks the profile's mandatory
       tool-disable / read-only flags or attempts to run an out-of-scope
       custom command before spawning.
     - Enforces the chosen pre-activation execution gate (from Unresolved
       Choice #2) and fails closed before spawning with a structured
       content-free diagnostic:
       - if pre-launch trusted binary identity verification is chosen, refuses
         any non-matching, untrusted, or tampered executable path;
       - if an enforceable OS-level read-only sandbox is chosen, refuses to
         spawn when the sandbox cannot be established or enforced, and proves
         a stub attempting to write to the workspace is blocked by the OS.
     - Refuses `.cmd`/`.bat`/`.ps1` batch shims and direct shell interpreters
       (`sh`, `bash`, `cmd.exe`, `powershell.exe`) before spawning.
     - Refuses missing, relative-ambiguous, or non-executable binary paths
       with a structured content-free diagnostic.
     - Enforces timeout and kills the full child process tree / process group
       (verified with a stub that spawns a grandchild or sleeps past timeout).
     - Aborts and kills the subprocess on stdout or stderr byte-cap overflow
       without unbounded memory growth.
     - Handles non-zero exit status and malformed/empty stdout cleanly without
       mutating source or leaking source bytes into diagnostics/logs.
     - Rejects proposal application when `SourceSnapshot` or `ByteRange`
       changed or when the target file was modified externally during the run.
2. **`mt-app` `nsh_testing::Headless` tests:**
   - Selecting a paragraph/section and invoking inline agent edit discloses the
     resolved CLI path, built-in adapter profile, mandatory tool-disabled argv
     flags, and exact selected byte scope on the consent card; cancelling the
     consent card spawns zero processes and leaves the buffer untouched.
   - Executing only after explicit one-use consent renders the inline diff
     (cold-struck removed text + hot proposed text).
   - `Accept` replaces only the selected byte range, preserves surrounding
     bytes verbatim, marks the tab dirty without saving to disk, and supports
     exact Undo.
   - `Reject` leaves the buffer byte-identical and clean.
   - Editing the selected range while the stub CLI is blocked refuses apply
     safely; pressing `Escape` mid-flight cancels the request, terminates the
     stub process, and discards late output.
   - Trying to invoke inline agent edit with an empty selection or an
     unconfigured/denied CLI shows an explicit diagnostic without opening
     consent or spawning a process.
3. **Workspace & architecture gates:**
   - `uv run --locked --project .harness .harness/mt.py check ci` passes
     (including `ui_durations_and_beziers_are_tokenized`).
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` passes
     and an explicit physical line-count check confirms every touched/new file
     is `<= 999 LOC`.
   - Live-desktop visual/motion checks remain deferred to the trailing Goals
     25–28 live-desktop verification target (Goal 29).
