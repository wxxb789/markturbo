# Goal 25–28 Core Design: Instruction & Skill Reading, Bilingual Review, Editing, and Local Agent Assist

**Status:** Locked shared invariants for Goals 25–28 (Owner Product Direction, 2026-12-13; Goals 26–28 refinement & contract amendment locked 2026-12-15).

This document holds the cross-goal invariants shared by
[Goal 25](../goals/archive/25-instruction-skill-discovery-and-fullscreen-reading.md) (merged in `09feeff`, PR #153),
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

1. **Goal 25 (shipped & archived, `09feeff`)** — Unified workspace +
   user-level discovery of instruction files and skills
   (`mt-core::agent_artifacts::inventory`, `state/artifacts.rs`,
   `ui/artifacts/`), plus distraction-free full-screen reading
   (`state/reading.rs`, `ui/reading.rs`, `ui/shell/stage.rs`).
2. **Goal 26 (`ready`)** — Non-destructive aligned side-by-side bilingual
   translation (retiring in-place whole-document overwrite; Copy stays
   non-mutating), left pane following active view mode, synced block-anchor
   scroll alignment, SQLite (`rusqlite` `bundled` + WAL) plaintext block cache
   in user app-data (`runtime_paths::data_dir()/translation-cache.db`), and
   reuse of the existing configured `TranslationService` endpoint only.
3. **Goal 27 (`ready`)** — Seamless in-place manual editing of instruction and
   skill files with debounced/coalesced large-file live preview, per-tab
   Undo/Redo preserved across tab switches, explicit atomic safe save (no
   implicit auto-save) with DPAPI recovery checkpoints, and byte-exact uniform
   LF/CRLF + BOM + encoding preservation.
4. **Goal 28 (`ready`)** — Selection-scoped inline agent-assisted editing via a
   built-in, pre-launch verified, read-only local coding agent CLI adapter
   (starting with `pi` strictly stdin → stdout with mandatory tool-disabling
   flags, isolated empty temp working directory, one-use consent, and inline
   diff Accept/Reject).

## Enduring Architectural Invariants

1. **Strict `mt-core` / `mt-app` boundary.**
   - `mt-core` remains completely free of UI, `nsh`, and WebView dependencies.
     Discovery (`agent_artifacts::inventory`), bilingual block alignment and
     SQLite translation cache (`translate`), lossless file I/O and atomic save
     (`document::io`), diff/hunk validation (`text_diff`, `review::revision`),
     and local read-only CLI adapter contracts live in `mt-core` with pure
     unit/integration tests.
   - `mt-app` owns window/UI state, `nsh` components, and vertical slices under
     `crates/mt-app/src/state/` and `crates/mt-app/src/ui/`.
   - `state/` must not reference `crate::ui::` except `crate::ui::motion`
     (enforced by `mt.py arch-metrics`). Slices talk through `AppState` methods
     and `TabSession`, never by reaching into another slice's fields.

2. **File-size discipline (`<= 999 LOC` per hand-written file).**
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
     (`motion::Heat`). Local actions (discovery, reading, cache hits,
     navigation, manual editing, local saves) never glow.
   - The overlay layer stays `PointerEvents::BoxNone`. Never mutate a WebView
     from render; use `web_dirty` + deferred signal updates.

4. **User-text safety, consent, storage, and privacy.**
   - Opening, discovering, reading, rendering, reading the local translation
     cache, manual editing, and local recovery remain 100% local-only
     operations; they send zero bytes externally and spawn zero subprocesses.
   - **Ordinary files stay ordinary files:**
     - Preserve detected encoding and UTF-8 BOM losslessly; preserve uniform LF
       and uniform CRLF line endings byte-for-byte; normalize mixed-EOL files
       via `mt-core::document::io::encoding::Newline::detect`'s
       majority-convention rule on save.
     - Explicit Save (`Mod+S` / `Shift+Mod+S`) plus DPAPI-encrypted recovery
       checkpoints (`mt-core::recovery`) only — never perform implicit
       auto-save on blur, timer, or tab switch.
     - Never hold open file handles between reads/writes or use restrictive
       Windows share modes; refuse silent overwrite on external modification.
   - **Non-destructive translation & local cache boundary (Goal 26):**
     - In-place whole-document translation overwrite is retired; the only
       translation outputs are the non-destructive side-by-side bilingual
       reading view and Copy translated text.
     - The local block cache lives in `runtime_paths::data_dir()/translation-cache.db`
       (SQLite via `rusqlite` `features = ["bundled"]`, WAL mode, respecting
       `MARKTURBO_DATA_DIR`, never inside git repos), storing plaintext UTF-8
       translated block values keyed solely by
       `SHA-256(source_block_bytes, target_language, provider_or_model_fingerprint)`
       with zero workspace/file paths and zero credentials, 64 MiB max size,
       30-day TTL, LRU eviction, fail-open cache-miss fallback on lock
       contention, corrupt-DB delete+rebuild, opt-out toggle, and one-click
       Clear in Settings.
     - Only the existing configured model endpoint behind `TranslationService`
       is used (no extra vendor catalog).
   - **One-use outbound consent & local read-only CLI boundary (Goal 28):**
     - Governed by the 2026-12-15 owner-approved amendment in
       [`PRODUCT.md`](../../PRODUCT.md) and
       [`docs/architecture.md`](../architecture.md).
     - Every remote model request (uncached Translation blocks, Review,
       Revision) and every built-in local coding agent CLI invocation requires
       explicit **one-use consent** via `ui/consent.rs` disclosing exact
       outbound scope and target identity. Zero silent per-session trust
       bypasses, zero automatic whole-file rewrites, zero unapproved mutations
       of source files.
     - Local agent CLI execution admits only built-in, pre-launch verified,
       read-only adapters (starting with `pi` strictly stdin → stdout with
       hard-coded tool-disabling flags), isolated empty temp `current_dir`,
       direct argv (refusing shell shims/interpreters and arbitrary custom
       executables), sanitized env, wall-clock timeout and stdout/stderr byte
       caps with Windows Job Object / process-group tree kill and
       `CREATE_NO_WINDOW`, and post-run `SourceSnapshot` + disk-stamp conflict
       verification.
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
