# Goal 27 — Seamless Direct Manual Editing & Safe Save on Large Files

Status: provisional — refine before activation

**Prerequisite:** [Goal 25](25-instruction-skill-discovery-and-fullscreen-reading.md) accepted (can run in parallel with or immediately after [Goal 26](26-side-by-side-bilingual-translation.md); if Goal 26 lands first, manual edits must also update or mark stale the bilingual translation pane cleanly).

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

Reviewing an `AGENTS.md`, `CLAUDE.md`, `.cursorrules`, or `SKILL.md` almost
always leads directly to small manual fixes — tightening a rule, fixing a path,
editing a skill's `references/` doc — and developers expect immediate,
jank-free editing with live preview and bulletproof file safety.

MarkTurbo already has strong foundations (`mt-core::document::io` lossless
atomic save + conflict detection + `FILE_SHARE_READ | WRITE | DELETE`,
DPAPI recovery checkpoints, `ui/document.rs` mounted editor, and Goal 22's
Edit/Split/Preview track). However, several gaps block frictionless manual
editing of instruction/skill files:

- Entering edit from reading/full-screen reading should be one seamless
  transition with caret/scroll continuity and instant live preview sync.
- Large Markdown files (e.g. 10,000+ lines) currently re-run full-document
  `preprocess_markdown` and full `TextView` markdown parsing synchronously on
  every keystroke (`ui/preview.rs::preview_of` recomputes on every `tab.text`
  signal change), risking typing jank and dropped input frames.
- Dirty-state clarity, per-tab undo/redo preservation across pane/view changes,
  and external-conflict/atomic-save edge cases (including `SKILL.md` and
  `references/*` files) need end-to-end verification under rapid editing.

After this goal ships, a developer can:

1. **Switch seamlessly from reading (including full-screen or bilingual view)
   into in-place manual editing** of any discovered instruction file,
   `SKILL.md`, or supporting `references/` file with live preview synchronized
   to the edited section.
2. **Edit large instruction/spec files without typing jank** — preview updates
   are debounced/coalesced or incrementally scheduled off the hot keystroke
   path so typing stays responsive while keeping the editor authoritative.
3. **Save with complete confidence** — atomic safe save preserves encoding,
   BOM, and line endings, surfaces clear dirty indicators and undo/redo state,
   detects external disk modifications without locking files or losing edits,
   and retires recovery checkpoints cleanly.

## Intended Scope & Invariants

- **Seamless read-to-edit transition (`mt-app`):**
  - One-step transition from reading / full-screen reading into Edit or Split
    mode, preserving reading position (scrolling the editor near the viewed
    heading/block where feasible) and keeping the editor mounted across
    Edit/Split/Preview and breakpoint crossings so caret, selection, and undo
    history survive.
  - Clear, restrained dirty-state indicator in the titlebar and sidebar row
    (using `ui::tokens` ink only; local edits never glow).
  - Keyboard-first save (`Mod+S`), Save As (`Shift+Mod+S`), and undo/redo
    (`Mod+Z` / `Shift+Mod+Z` or `Mod+Y`) work reliably without focus loss.
- **Zero-jank live preview on large files (`mt-core` + `mt-app`):**
  - Decouple keystroke commits in the source editor from heavy preview
    preprocessing/rendering (e.g. coalesced debounce + background or budgeted
    reparse with `TicketSlot` latest-wins cancellation, so rapid typing never
    queues redundant full-document parses on the UI thread).
  - Preserve `web_dirty` deferral for Web compatibility preview and keep
    `mt-core` parsing pure and deterministic.
  - If Goal 26's bilingual pane is active, manual edits mark only touched
    blocks stale (or reflect cached blocks) without blocking keystrokes or
    triggering automatic network calls.
- **Atomic safe save & text safety (`mt-core` + `mt-app`):**
  - Exercise and harden lossless atomic save across all instruction and skill
    file types (`.cursorrules`, `AGENTS.md`, `CLAUDE.md`, `SKILL.md`,
    `references/*.md`) including uniform LF, uniform CRLF, mixed line endings
    (preserving `mt-core::document::io::encoding::Newline::detect`'s documented
    majority-convention rule — or explicitly documenting any change if
    per-line preservation is adopted), UTF-8 BOM, non-UTF-8 encodings,
    symlinked instruction files, and concurrent external writes (conflict
    banner + reload/overwrite/Save As choices).
  - Preserve **explicit Save** semantics (`Mod+S` / `Shift+Mod+S`) plus
    encrypted local recovery checkpoints (`mt-core::recovery`); never perform
    implicit auto-save on blur, timer, or tab switch.
  - Never hold open file handles between reads/writes; never silently clobber
    external edits; clear dirty state and retire the tab's recovery checkpoint
    only after verified atomic commit.
- **Architecture & size:**
  - Keep every modified/new file `<= 999 LOC`, `mt.py arch-metrics` clean, and
    100% local-only (zero outbound traffic).

## Unresolved Choices — Refine Before Activation

Before flipping `Status:` to `ready`, settle these outcome choices (with
recommended defaults noted):

1. **Per-tab undo history across tab switches:** `docs/goal-21-acceptance.md`
   records that switching tabs currently remounts the `nsh` `Editor` and clears
   its undo stack. Decide whether Goal 27 introduces a `mt-core` or `state`
   per-tab undo stack (or leverages an `nsh` API if available) so undo survives
   tab switches, or keeps undo scoped to the mounted active tab across view
   and settings transitions only. *(Recommended default: inspect `nsh` 0.9.0+
   capabilities when activating Goal 27; if a lightweight `mt-core` undo stack
   or retained editor state fits cleanly within one PR, include per-tab undo
   survival.)*
2. **Large-file responsiveness oracle (headless vs. deferred live frame
   probe):** Finalize the deterministic headless invariant for "zero-jank on
   large files" — strictly separated from wall-clock timing checks:
   - **Deterministic UI/scheduling oracle (CI gate):** a burst of N rapid edits
     on the 10,000-line fixture (`fixtures/perf/large-10k.md`) coalesces to
     bounded preview rebuilds (verified via an explicit rebuild counter, zero
     wall-clock sleeps) and drops superseded background parses via `TicketSlot`.
   - **Separate core parse regression guard:** existing
     `crates/mt-core/tests/performance.rs` (`parses_a_10k_line_document_quickly`)
     remains a loose algorithmic regression guard in `mt-core`, not a UI
     responsiveness proof.
   - **Live-desktop frame-time oracle:** deferred to the trailing Goals 25–28
     live-desktop verification target (Goal 29).
3. **Mixed line-ending policy:** Confirm whether Goal 27 retains `mt-core`'s
   current majority-rule `Newline::detect` normalization on save (writing
   dominant CRLF or LF while keeping uniform files byte-identical) or extends
   `LoadedFile` for exact per-line mixed-EOL preservation. *(Recommended
   default: retain current majority-rule `Newline::detect` and cover uniform
   LF, uniform CRLF, and mixed-EOL majority behavior with explicit regression
   tests.)*

## Provisional Basis for Acceptance

Once refined to `ready`, completion will be verified headlessly with zero human
intervention via:

1. **`mt-core` tests:**
   - Round-trip atomic save (byte-exact uniform LF and uniform CRLF, BOM, and
     encoding preservation, plus explicit coverage of the `Newline::detect`
     majority-convention rule for mixed-EOL files), external-modification refusal,
     concurrent rename-over safety, and symlink target preservation for
     `.cursorrules`, `AGENTS.md`, `SKILL.md`, and `references/*`.
   - Existing core parse regression guard
     (`cargo test --profile ci -p mt-core --test performance`,
     `parses_a_10k_line_document_quickly`) continues to pass independently of
     the deterministic UI coalescing tests.
2. **`mt-app` `nsh_testing::Headless` tests:**
   - Seamless read/full-screen → edit transition preserves caret/scroll/undo
     and updates live preview.
   - Rapid edit burst on a large document coalesces preview rebuilds
     deterministically (verified via generation/rebuild counter, not wall-clock
     sleeps) and never applies a superseded preview snapshot.
   - Explicit Save semantics hold: editing dirties the buffer without writing
     to disk on blur/tab switch, dirty indicator appears on edit and clears on
     `Mod+S` save, recovery checkpoint retires on save, and external disk
     changes raise the conflict banner instead of overwriting.
3. **Workspace & architecture gates:**
   - `uv run --locked --project .harness .harness/mt.py check ci` passes
     (including `ui_durations_and_beziers_are_tokenized`).
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` passes
     and an explicit physical line-count check confirms every touched/new file
     is `<= 999 LOC`.
   - Live-desktop typing frame-cost measurements (`mt.py probe frame`) remain
     deferred to the trailing Goals 25–28 live-desktop verification target
     (Goal 29).
