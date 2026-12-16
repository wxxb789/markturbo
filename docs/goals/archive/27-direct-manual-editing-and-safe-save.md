# Goal 27 — Seamless Direct Manual Editing & Safe Save on Large Files

Status: archived — merged in `9b69f2c` (PR #156, 2026-12-16); functional live-desktop manual editing, per-tab Undo/Redo & explicit safe-save verified in [Goal 29 live-desktop evidence](../../goal-29-live-desktop-e2e.md); ≥60 Hz typing frame-cost probe tracked in [Goal 24](../24-gui-e2e-verification.md#6-deferred-60-hz-motion--frame-cost-checks-from-goals-2628)

**Prerequisite:** [Goal 25](25-instruction-skill-discovery-and-fullscreen-reading.md) merged (`09feeff`, PR #153 — unified artifact discovery and full-screen reading surface in place). Can run in parallel with or immediately after [Goal 26](26-side-by-side-bilingual-translation.md); if Goal 26 is already merged when Goal 27 runs, manual edits must also mark touched bilingual blocks stale without blocking keystrokes or triggering network calls.

**Core Design:** [Goals 25–28 Core Design](../../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

Reviewing an `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, or `SKILL.md` almost
always leads directly to small manual fixes — tightening a rule, fixing a path,
editing a skill's `references/` doc — and developers expect immediate,
jank-free editing with live preview, intact undo/redo across tabs, and
bulletproof file safety.

MarkTurbo already has strong foundations (`mt-core::document::io` lossless
atomic save + conflict detection + `FILE_SHARE_READ | WRITE | DELETE`,
DPAPI recovery checkpoints in `mt-core::recovery`, `ui/document.rs` mounted
editor, `state/reading.rs` full-screen reading, and Edit/Split/Preview view
tracks). However, three gaps block frictionless manual editing of instruction
and skill files:

1. **Tab switches lose Undo/Redo:** `ui/document.rs::column` keys the `nsh`
   `Editor` by `tab.id`, and `nsh-base 0.9.0`'s `Editor` keeps its undo/redo
   stack internally inside its private `buffer` without an export/import API —
   so switching from Tab A to Tab B and back remounts the editor and wipes
   Tab A's undo/redo history (previously recorded as a known limit in
   `docs/goal-21-acceptance.md`).
2. **Synchronous full-document preview rebuilds on every keystroke:**
   `ui/preview.rs::preview_of` currently computes `preprocess_markdown`
   synchronously inside a reactive `Memo<String>` on every `tab.text` change,
   and `TextView` re-parses the full Markdown synchronously on the UI thread —
   risking typing jank on 10,000-line files (`fixtures/perf/large-10k.md`).
3. **End-to-end read-to-edit continuity & safe-save hardening:** entering Edit
   or Split from Preview / Full-Screen Reading should preserve reading position
   and focus cleanly, dirty-state indicators and explicit Save semantics must
   hold across all instruction/skill artifact types (including `.cursorrules`,
   `SKILL.md`, `references/*`, symlinks, and mixed-EOL files).

After this goal ships, a developer can:

1. **Switch seamlessly from reading (Preview, Full-Screen Reading, or Bilingual
   view) into in-place manual editing** of any discovered instruction file,
   `SKILL.md`, or supporting file with reading-position continuity and live
   preview synchronized to the edited section.
2. **Keep per-tab Undo/Redo history across tab switches** as well as across
   Edit/Split/Preview, Full-Screen Reading, and Settings transitions.
3. **Edit large Markdown files without typing jank** — bursts of keystrokes
   coalesce into bounded preview rebuilds off the hot keystroke path with
   `TicketSlot` latest-wins cancellation.
4. **Save explicitly with complete confidence** (`Mod+S` / `Shift+Mod+S`) —
   never implicit auto-save — with DPAPI recovery checkpoints, byte-exact
   uniform LF/CRLF + UTF-8 BOM + encoding preservation, majority-convention
   mixed-EOL handling, and external-change conflict safety.

## Scope & Contracts

### 1. Lightweight Per-Tab Undo/Redo Stack Across Tab Switches (`mt-core` + `mt-app`)

- Because `nsh-base 0.9.0`'s `Editor` does not expose serializable undo history
  on `EditorApi`, implement a clean, bounded, lightweight **per-tab Undo/Redo
  history stack** (pure data structure in `mt-core` or `crates/mt-app/src/state/`
  stored per tab inside `TabSession` in `state/tabs.rs`, dropped cleanly when
  a tab closes).
- **Invariants:**
  - Records edits made to each tab (capturing text/diff entries plus
    caret/selection `SourceSelection` / `EditorAnchor` snapshot where
    available) with a sensible bounded entry/byte limit and coalescing of
    contiguous typing bursts if helpful, while ensuring distinct edits and
    programmatic/revision edits undo cleanly.
  - Survives **tab switches** (`Tab A -> Tab B -> Tab A`), **view-mode
    switches** (`Edit <-> Split <-> Preview`), **Full-Screen Reading
    enter/exit**, and **Settings open/close** without losing undo or redo
    steps.
  - Re-bind or intercept `Mod+Z` (Undo) and `Shift+Mod+Z` / `Mod+Y` (Redo) when
    the source editor has focus (keeping `state/revision.rs` / `RevisionLedger`
    undo precedence intact while an Approved Revision session is active, and
    avoiding double-undo with `nsh`'s internal buffer undo).
  - Keep `tab.dirty` accurate: undoing back to the last saved revision (clean
    baseline) clears `tab.dirty` (or tracks clean-save mark faithfully) and
    redoing restores `tab.dirty == true`.
  - Clean reload from disk (`adopt_disk_version` in `state/guard.rs`) resets
    the tab's undo/redo baseline cleanly so undo cannot silently resurrect
    pre-reload bytes over an explicitly reloaded file.
  - Update the outdated "tab switch clears undo" comment in
    `crates/mt-app/src/ui/document.rs` once per-tab undo survival ships.

### 2. Seamless Read-to-Edit Transition & Dirty-State Clarity (`mt-app`)

- Provide a one-step transition from Preview or Full-Screen Reading
  (`state/reading.rs`) directly into Edit or Split mode (accessible control +
  keyboard path), exiting full-screen reading cleanly, focusing the source
  editor, and positioning/scrolling the editor near the currently viewed
  heading/block where feasible.
- Preserve mounted editor continuity across Edit/Split/Preview, Full-Screen
  Reading, Settings, and layout breakpoint crossings (`1040 px` / `1280 px`).
- Display clear, restrained dirty-state indicators in the titlebar and sidebar
  row using `ui::tokens` ink only (local editing never emits `motion::Heat`).
- Keyboard shortcuts `Mod+S` (Save), `Shift+Mod+S` (Save As), `Mod+Z` (Undo),
  and `Shift+Mod+Z` / `Mod+Y` (Redo) work reliably without focus loss.

### 3. Zero-Jank Coalesced Live Preview on Large Files (`mt-app` + `mt-core`)

- Decouple keystroke commits in `ui/document.rs` from heavy preview
  preprocessing (`ui/preview.rs::preprocess_markdown`) and Markdown rendering:
  - Replace the synchronous per-keystroke `preview_of` recomputation with a
    **coalesced/debounced preview scheduler** using `TicketSlot` latest-wins
    cancellation (running `preprocess_markdown` off the hot UI keystroke path
    and dropping any superseded parse before it commits to the rendered preview
    signal).
  - Expose an explicit, test-observable **preview rebuild counter** (e.g.
    behind `#[cfg(any(test, feature = "test-vault"))]` or on `AppState`) so
    headless tests verify coalescing deterministically with **zero wall-clock
    sleeps**.
  - Preserve deferred WebView HTML generation through `WebDocument::new`'s
    effect/signal boundary in `ui/preview/web_pane.rs` (never mutate a WebView
    from render).
  - If Goal 26's bilingual pane is present on `main`, manual edits mark only
    touched blocks stale (or reflect cached blocks) without blocking keystrokes
    or triggering automatic outbound requests.
- **Locked Large-File Responsiveness Oracle (three strictly separated tiers):**
  1. **Deterministic headless UI/scheduling oracle (Goal 27 CI gate):** a burst
     of `N` rapid edits (e.g. `N >= 20`) on `fixtures/perf/large-10k.md` driven
     through a deterministic injectable/manual debounce clock or scheduler
     schedules and commits **exactly 1** preview rebuild once the debounce
     window fires (zero wall-clock sleeps), and a controlled out-of-order
     completion test proves that an older in-flight parse finishing after a
     newer generation is dropped via `TicketSlot` and can never overwrite the
     newer preview snapshot.
  2. **Separate core parse regression guard (`mt-core`):** existing
     `crates/mt-core/tests/performance.rs`
     (`parses_a_10k_line_document_quickly`,
     `repeated_edits_do_not_accumulate_cost`) remains a standalone algorithmic
     regression guard in `mt-core`, not a UI responsiveness proof.
  3. **Live-desktop frame-time probe:** deferred to Goal 29 (`mt.py probe
     frame` on an active Windows 11 x64 desktop).

### 4. Explicit Atomic Safe Save, EOL Preservation & Conflict Safety (`mt-core` + `mt-app`)

- **Explicit Save only:** Preserve explicit Save (`Mod+S`) and Save As
  (`Shift+Mod+S`) plus encrypted local DPAPI recovery checkpoints
  (`mt-core::recovery`); **never** perform implicit auto-save on blur, timer,
  or tab switch.
- **Lossless encoding, BOM, and EOL rules (`mt-core::document::io`):**
  - Uniform LF files round-trip byte-for-byte as LF; uniform CRLF files
    round-trip byte-for-byte as CRLF.
  - UTF-8 BOM and detected non-UTF-8 encodings (e.g. GBK, Shift-JIS) are
    preserved losslessly.
  - Mixed-EOL files follow `mt_core::document::io::Newline::detect`'s
    **majority-convention rule** on save (with exact ties `crlf == lf`
    resolving to `Newline::Lf`, explicitly verified by unit tests).
- **Artifact coverage & file safety:**
  - Verify atomic safe save, external-modification refusal, symlink target
    preservation, and full Windows sharing (`FILE_SHARE_READ | WRITE | DELETE`
    with zero long-lived open handles on source files, while preserving the
    short-lived `FILE_SHARE_READ` verification handle for internal backup
    deletion in `crates/mt-core/src/document/io/commit/windows_replace.rs`)
    across `.cursorrules`, `AGENTS.md`, `CLAUDE.md`, `SKILL.md`, and
    `references/*.md`.
  - Clear dirty state and retire the tab's DPAPI recovery checkpoint only after
    a verified atomic commit; never silently clobber external disk edits (raise
    the conflict banner with Reload / Overwrite / Save As).
- **Architecture & size invariants:**
  - 100% local-only (zero outbound network traffic, zero `motion::Heat`).
  - Keep every new/modified hand-written source and test file `<= 999 LOC`,
    `mt.py arch-metrics` clean (`oversized_files: []`,
    `state_to_ui_refs: []`), and `ui_durations_and_beziers_are_tokenized`
    passing.
- **Non-goals for Goal 27:** side-by-side bilingual translation (Goal 26),
  inline local agent CLI editing (Goal 28), implicit auto-save, or live-desktop
  frame-cost/UIA measurements (Goal 29).
- **Reversible defaults:** Stop and report at once only if an irreversible or
  out-of-bounds decision arises. Otherwise take and report clean, reversible
  defaults (such as undo-stack capacity cap, typing-coalesce window, and
  preview debounce interval).

## Basis for Acceptance (Done when)

Every item below is verified headlessly during the run without human
intervention, and the final report pairs each item with its exact command and
result:

1. **Core safe-save, EOL, undo-stack & parse-guard tests pass (`mt-core`):**
   - Round-trip atomic save tests prove byte-exact preservation of uniform LF,
     uniform CRLF, UTF-8 BOM, and legacy encoding, plus explicit verification
     of `mt_core::document::io::Newline::detect`'s majority-convention rule
     (including `crlf == lf` LF tie-breaker) on mixed-EOL inputs.
   - External-modification conflict refusal, concurrent rename-over safety, and
     symlink target preservation pass for `.cursorrules`, `AGENTS.md`,
     `CLAUDE.md`, `SKILL.md`, and `references/*.md`.
   - Unit tests for the per-tab Undo/Redo stack prove multi-step undo/redo,
     redo truncation on new edit, clean-save-mark dirty tracking, bounded
     capacity eviction, and reset on reload.
   - Existing core parse regression guard passes:
     `cargo test --profile ci -p mt-core --test performance`
     (`parses_a_10k_line_document_quickly` and
     `repeated_edits_do_not_accumulate_cost`).
2. **Headless editing, per-tab Undo/Redo, large-file coalescing & save tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests (selecting controls via stable `.test_id(..)`
     and accessible labels) prove:
     - **Per-tab Undo/Redo across tab switches:** edit Tab A, switch to Tab B,
       edit Tab B, switch back to Tab A → `Mod+Z` undoes Tab A's edit cleanly
       and `Shift+Mod+Z` / `Mod+Y` redoes it, while Tab B retains its own
       independent undo/redo stack; undo/redo also survives Edit/Split/Preview,
       Full-Screen Reading enter/exit, and Settings open/close, and returns
       `dirty == false` when undone to the saved baseline (including true
       dirty-baseline verification: editing after a save marks dirty, undoing
       back to the saved revision clears dirty, and undoing *past* the saved
       revision into pre-save history keeps `dirty == true` because the buffer
       again differs from disk).
     - **`RevisionLedger` precedence & interaction:** while an Approved
       Revision session is active, `Mod+Z` preserves `RevisionLedger` undo
       precedence; when a manual edit touches an active proposal hunk, the
       ledger refuses stale apply/revert cleanly without corrupting the buffer
       or per-tab undo stack.
     - **Seamless read/full-screen → edit transition:** entering edit from
       Preview or Full-Screen Reading restores editing focus without losing
       document state and updates live preview.
     - **Deterministic large-file preview coalescing (zero wall-clock sleeps):**
       using a deterministic manual/injectable scheduler clock (zero
       wall-clock sleeps), a burst of `N >= 20` rapid edits on
       `fixtures/perf/large-10k.md` schedules and commits **exactly 1**
       preview rebuild (verified via the explicit rebuild counter); a second
       controlled out-of-order completion test forces an older in-flight parse
       to finish after a newer parse and proves `TicketSlot` drops the stale
       snapshot so the newer preview is never overwritten.
     - **Explicit Save & conflict safety:** editing sets the dirty indicator
       without writing to disk on blur or tab switch; `Mod+S` commits
       atomically, clears the dirty indicator, and retires the tab's recovery
       checkpoint; `Shift+Mod+S` Save As writes atomically to the new target,
       rebinds tab path/stamp cleanly, clears dirty, and retires the old
       recovery checkpoint; an external disk modification triggers the
       conflict banner instead of silently overwriting.
3. **Workspace & architecture gates pass:**
   - `uv run --locked --project .harness .harness/mt.py check ci` exits `0`
     (`GATE: PASS`), including
     `ui::motion::tests::ui_durations_and_beziers_are_tokenized`.
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` exits `0`
     with empty `oversized_files` and `state_to_ui_refs`.
   - Explicit physical line-count check over all added and modified
     hand-written source and test files confirms every file is `<= 999 LOC`.
   - `docs/architecture.md` and `docs/goal-21-acceptance.md` (or inline
     `ui/document.rs` doc comments) stay consistent with per-tab undo survival.
4. **Deferred live-desktop verification recorded, not faked:**
   - Live-desktop typing frame-cost measurements (`mt.py probe frame`) on
     Windows 11 x64 are recorded as pending for Goal 29, never claimed from
     headless runs.
