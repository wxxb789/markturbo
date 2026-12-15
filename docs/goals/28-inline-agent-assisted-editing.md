# Goal 28 — Inline Agent-Assisted Editing via Local Coding Agent CLI

Status: provisional — refine before activation

**Prerequisite:** [Goal 27](27-direct-manual-editing-and-safe-save.md) accepted (reliable in-place editing, selection coordinates, dirty/undo tracking, and atomic safe save in place).

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

When reviewing an instruction file (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`)
or a Skill (`SKILL.md` / `references/*`), developers frequently want to select
a single verbose or ambiguous paragraph or section and ask their local coding
agent (such as the `pi` coding agent CLI or another configured local CLI tool)
to rewrite, tighten, clarify, or translate just that selection — then inspect
the exact inline diff and accept or reject it before anything touches the file.

MarkTurbo already owns the core building blocks for safe model-proposed edits:
`SourceSelection` UTF-16→byte-range mapping (`state/editor_bridge.rs`),
`RevisionProposal` / `RevisionHunk` validation (`mt-core::review::revision`),
`RevisionLedger` (`state/revision_ledger.rs` — which tracks live byte ranges,
refuses stale writes if the user edited the touched span, and supports exact
undo/reject), the Afterglow consent card (`ui/consent.rs`), and cold-struck /
hot-proposed inline diff decorations (`ui/revision.rs`, `ui/glow.rs`).

What does not exist yet is a **local coding agent CLI adapter** that takes an
explicitly selected byte range plus a short user instruction (rewrite / tighten
/ translate / custom prompt), invokes the configured local CLI safely without
granting autonomous filesystem write access, parses the proposed replacement
into a validated selection-scoped diff, and lets the user accept or reject it
inline.

After this goal ships, a developer can:

1. **Select any paragraph or section and invoke an inline agent edit** with a
   quick action (e.g. Tighten, Rewrite, Translate) or brief custom instruction.
2. **See explicit scope disclosure and run a configurable local CLI adapter**
   (defaulting to a clean adapter contract supporting `pi` and custom local
   commands) in a bounded, cancellable, non-blocking subprocess that never
   writes directly to the user's file.
3. **Review the exact inline diff and explicitly Accept or Reject** — accepting
   applies only the validated replacement to the exact selected span (dirtying
   the buffer without auto-saving, fully undoable); rejecting or pressing
   `Escape` leaves the document byte-identical.

## Intended Scope & Invariants

- **Configurable local agent CLI adapter (`mt-core`):**
  - Define a narrow, vendor-neutral `AgentEditAdapter` boundary in `mt-core`
    with structured request/response types: selected source bytes, surrounding
    non-editable context window (explicitly bounded and disclosed), user
    instruction/action kind, and returned replacement text (plus optional
    rationale/diagnostics).
  - Ship a configurable CLI runner adapter (supporting `pi` print/headless mode
    and user-configured executable + argument template in `SettingsData`) with
    strict subprocess hygiene:
    - Direct `Command` invocation with argv array (never `sh -c` or
      `cmd.exe /C` shell interpolation; refuse `.cmd`/`.bat` or shell
      metacharacter injection hazards).
    - Pass prompt/selection payload over **stdin** (never in process command-line
      arguments, honoring the credential/content privacy invariant).
    - Enforce explicit timeout, bounded stdout/stderr byte cap, process-group
      termination on cancel/timeout, and Windows `CREATE_NO_WINDOW` so no
      flashing console window appears.
    - Run read-only with respect to the user's workspace (the adapter returns
      proposed text on stdout; MarkTurbo alone mutates the in-memory editor
      buffer after user approval).
- **Validated selection diff & ledger integration (`mt-core` + `mt-app`):**
  - Validate the adapter's returned replacement against the frozen
    `SourceSnapshot` and selected `ByteRange`, producing a local diff/proposal
    (reusing `mt-core::text_diff` and/or `RevisionProposal` + `RevisionLedger`)
    so every hunk is anchored to exact bytes.
  - If the user edits the selected span while the agent CLI is running, refuse
    automatic application cleanly with a clear status notice and never corrupt
    the buffer.
- **Consent, inline review UI, and cancellation (`mt-app`):**
  - Disclose the exact executable identity, selected byte count (and any
    disclosed surrounding context bytes), and prompt instruction before
    invoking the external CLI (explicit consent via the consent card or
    per-session trust decision — to be finalized before activation).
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

1. **Exact `pi` CLI invocation contract:** Confirm the exact non-interactive
   flags and output format for `pi` (e.g. `pi -p` / JSON or plain-text stdout
   extraction, disabling tool use / filesystem writes via CLI flags) and how
   custom user adapters declare their argv template and stdout parsing mode.
2. **Product Contract alignment (`PRODUCT.md`):** `PRODUCT.md` currently lists
   "running prompts or acting as a coding agent" as an explicit v0.1 non-goal.
   Confirm and record the owner amendment clarifying that invoking a
   user-configured local CLI purely as a read-only text-transformation backend
   with inline diff approval (no autonomous tool execution or silent writes) is
   authorized under the 2026-12-13 product direction.
3. **Consent granularity for local CLI runs:** Whether every inline agent edit
   requires the full 900 ms hold-to-send consent card (matching remote HTTP
   endpoints) or a faster explicit confirm/session-scoped consent when the
   executable is a verified local binary (remembering that a local coding agent
   CLI itself usually forwards the prompt to a remote LLM!). *(Recommended
   default: treat local coding agent CLIs as outbound-capable and require
   explicit consent disclosure naming the executable and exact bytes sent.)*
4. **Context window around selection:** Whether to send strictly the selected
   bytes only, or optionally include the enclosing heading/paragraph neighbors
   as read-only context (disclosed in the consent manifest). *(Recommended
   default: selection-only by default, with optional toggle for enclosing
   section context.)*

## Provisional Basis for Acceptance

Once refined to `ready`, completion will be verified headlessly with zero human
intervention using deterministic mock/stub CLI binaries (zero real LLM calls,
zero network access):

1. **`mt-core` adapter & subprocess tests:**
   - Deterministic stub executable tests prove: stdin payload delivery (no
     source text in argv), exact stdout replacement extraction, timeout
     enforcement and child process termination, oversized-output rejection,
     non-zero exit and malformed-output diagnostics, and shell-injection
     refusal.
   - Proposal/diff validation binds strictly to `(SourceSnapshot, ByteRange)`
     and refuses application if the underlying span changed.
2. **`mt-app` `nsh_testing::Headless` tests:**
   - Selecting a paragraph/section and invoking inline agent edit discloses the
     configured CLI and exact selected byte scope, executes the stub CLI only
     after approval, and renders the inline diff.
   - `Accept` replaces only the selected byte range, preserves surrounding
     bytes verbatim, marks the tab dirty without saving to disk, and supports
     exact Undo.
   - `Reject` leaves the buffer byte-identical and clean.
   - Editing the selected range while the stub CLI is blocked refuses apply
     safely; pressing `Escape` mid-flight cancels the request, terminates the
     stub process, and discards late output.
3. **Workspace & architecture gates:**
   - `uv run --locked --project .harness .harness/mt.py check ci` passes.
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` passes
     and every touched/new file is `<= 999 LOC`.
   - Live-desktop visual/motion checks remain deferred per Goal 24.
