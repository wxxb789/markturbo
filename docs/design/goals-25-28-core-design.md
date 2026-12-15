# Goal 25–28 Core Design: Instruction & Skill Reading, Bilingual Review, Editing, and Local Agent Assist

**Status:** Shared invariants for Goals 25–28 (Owner Product Direction, 2026-12-13).

This document holds the cross-goal invariants shared by
[Goal 25](../goals/25-instruction-skill-discovery-and-fullscreen-reading.md),
[Goal 26](../goals/26-side-by-side-bilingual-translation.md),
[Goal 27](../goals/27-direct-manual-editing-and-safe-save.md), and
[Goal 28](../goals/28-inline-agent-assisted-editing.md). Each goal links here
instead of repeating or drifting from these contracts.

## Product Direction

MarkTurbo is evolving into a fast viewer and reviewer for project-level and
user-level agent instruction files (`AGENTS.md`, `CLAUDE.md`, `.cursorrules`,
`.cursor/rules/*`, `*.instructions.md`, and equivalent harness conventions) and
Agent Skills (`SKILL.md` plus supporting `references/`, `scripts/`, and
`assets/`).

Four outcomes build toward this direction in order, one goal per PR:

1. **Goal 25** — Unified workspace + user-level discovery of instruction files
   and skills, plus distraction-free full-screen reading.
2. **Goal 26** — Aligned side-by-side bilingual translation (original Markdown on
   the left, translated reading view on the right) with synced scroll/paragraph
   alignment, local caching, and provider abstraction.
3. **Goal 27** — Seamless in-place manual editing of instruction and skill files
   with live preview, atomic safe save, undo/dirty state, and zero-jank
   responsiveness on large files.
4. **Goal 28** — Inline agent-assisted editing on a selected paragraph or
   section via a built-in verified read-only local coding agent CLI adapter
   (e.g. `pi` with all tools disabled), with inline diff review and explicit
   accept/reject.

## Enduring Architectural Invariants

1. **Strict `mt-core` / `mt-app` boundary.**
   - `mt-core` remains completely free of UI, `nsh`, and WebView dependencies.
     Discovery, alignment/caching, lossless file I/O, atomic save, diff/hunk
     validation, and local CLI adapter contracts live in `mt-core` with pure
     unit/integration tests.
   - `mt-app` owns window/UI state, `nsh` components, and vertical slices under
     `crates/mt-app/src/state/` and `crates/mt-app/src/ui/`.
   - `state/` must not reference `crate::ui::` except `crate::ui::motion`
     (enforced by `mt.py arch-metrics`). Slices talk through `AppState` methods
     and `TabSession`, never by reaching into another slice's fields.

2. **File-size discipline (`<= 1,000 LOC` per hand-written file).**
   - Every new or substantially touched source and test file stays strictly
     under 1,000 physical lines (`<= 999 LOC`), matching the post-PR #148
     codebase convention. Split along deep-module seams rather than dumping
     helpers into an existing file.
   - Verify this explicitly on every changed/added file (physical line-count
     check); `mt.py arch-metrics` enforces the separate Goal 23 `<= 1,500`
     production-line ceiling and `state -> ui` coupling rule, not the 999
     physical-line convention.

3. **Afterglow UI & motion tokens.**
   - All colours, typography, spacing, and radii come from `ui::tokens` (reading
     `tokens::palette()` inside style closures; using `tokens::FONT_*` lists so
     Windows DirectWrite selects embedded Martian Grotesk/Mono instances).
   - Every animation duration and curve comes from `ui::motion` tokens (zero raw
     duration/easing literals in `ui/`, enforced by the existing AST test
     `ui::motion::tests::ui_durations_and_beziers_are_tokenized` inside
     `mt.py check ci`). Honour `motion::reduced_motion()`.
   - Only model output, outbound data, and agent-proposed edits emit light
     (`motion::Heat`). Local actions (discovery, reading, navigation, manual
     editing, local saves) never glow.
   - The overlay layer stays `PointerEvents::BoxNone`. Never mutate a WebView
     from render; use `web_dirty` + deferred signal updates.

4. **User-text safety, consent, and privacy.**
   - Opening, discovering, reading, rendering, manual editing, and local
     recovery remain 100% local-only operations; they send zero bytes externally.
   - Ordinary files stay ordinary files: preserve detected encoding and BOM
     losslessly and preserve uniform LF/CRLF line endings byte-for-byte
     (mixed-EOL files follow `mt-core::document::io::encoding::Newline::detect`'s
     majority-convention rule on save, matching Goal 27); never hold long-lived
     file handles or restrictive Windows share modes; refuse silent overwrite
     on external modification.
   - Any operation that transmits document text to a remote model endpoint or
     invokes an external agent CLI discloses exact outbound scope and requires
     explicit user consent before execution. No silent sends, no automatic
     whole-file rewrites, no unapproved mutations of source files. Any goal
     that expands outbound operations or alters the explicit non-goals in
     `PRODUCT.md` requires an owner-approved `PRODUCT.md` / `docs/architecture.md`
     contract amendment as a prerequisite before activation.
   - Credentials, secrets, and user document content never enter settings
     plaintext, logs, process arguments, telemetry, or test/acceptance evidence.
   - Keep `panic = "unwind"` and the vendored RaTeX allocation clamp
     (`vendor/ratex-parser` 0.1.15).

5. **Zero-human automated verification and GUI E2E deferral.**
   - Every goal (25–28) must be strictly verifiable headlessly via
     `uv run --locked --project .harness .harness/mt.py check ci` (which runs
     `fast`, Clippy, `mt-core` tests, and `mt-app` `nsh_testing::Headless`
     suites, including `ui_durations_and_beziers_are_tokenized`), plus
     `mt.py arch-metrics` and an explicit physical line-count check
     (`<= 999 LOC` on every new/touched hand-written file).
   - New UI controls expose stable `.test_id(..)` and accessible labels so
     `nsh_testing::Headless` drives every workflow deterministically without a
     live desktop, fixed `sleep`/`wait` synchronization, or network access.
   - Live-desktop visual inspection, OS-compositor window-mode/frame-cost
     probes (`mt.py probe frame`), and native Windows UIA acceptance runs for
     the Goals 25–28 series are deferred from per-goal PR gates (following the
     same deferral pattern established in
     [Goal 24](../goals/24-gui-e2e-verification.md) for Goal 21, without
     overloading Goal 24's Goal 21-only scope). They belong to a dedicated
     trailing live-desktop verification target (to be drafted as **Goal 29**
     once Goals 25–28 land) on an active, unlocked Windows 11 x64 desktop.
