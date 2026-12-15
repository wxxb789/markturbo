# Goal 26 — Aligned Side-by-Side Bilingual Translation

Status: ready

**Prerequisite:** [Goal 25](archive/25-instruction-skill-discovery-and-fullscreen-reading.md) merged (`09feeff`, PR #153 — unified `agent_artifacts::inventory` discovery and `state/reading.rs` / `ui/reading.rs` full-screen reading surface are in place).

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

Non-native English developers reviewing long `AGENTS.md`, `CLAUDE.md`,
`.cursorrules`, or `SKILL.md` files need to read the authoritative English
instructions alongside a faithful translation without overwriting or losing
sight of the exact source text.

Today, `mt-core::translate` performs lossless Markdown segmentation (`Segment`
— holding fenced code, inline code, links, math, and YAML frontmatter verbatim
while translating prose) behind the synchronous `TranslationService` trait,
and `crates/mt-app/src/state/translation.rs` runs a consent-gated request via
`PreparedTranslation` — **but** when a translation returns,
`state/translation.rs` calls `state.write_model_text(&tab, translated)` and
**overwrites the active editor buffer in place**. There is no non-destructive
bilingual reading view, no paragraph/block alignment, no synced scroll, and no
persistent local block cache.

After this goal ships, a developer can:

1. **Review any instruction, skill, or Markdown file in a non-destructive
   aligned side-by-side bilingual view** — original on the left (following the
   active view mode: rendered Markdown in Preview / Full-Screen Reading, and
   editable source in Split), translated reading view on the right — plus
   non-mutating Copy of the translated text, with in-place whole-document
   buffer overwrite retired.
2. **Navigate effortlessly across long files** — scrolling or focusing a
   top-level block on one side keeps the corresponding source/translated block
   aligned on the other side, even with unequal English/CJK heights, while code
   fences, YAML frontmatter, math, inline code, and link targets remain
   byte-identical.
3. **Avoid redundant model calls via a local content-addressed SQLite block
   cache** — re-opening a document or editing one paragraph reuses cached
   translations for unchanged blocks with zero outbound traffic and only
   requests translation for uncached/changed blocks after explicit one-use
   consent.

## Scope & Contracts

### 1. Retire In-Place Whole-Document Overwrite (`mt-app`)

- Remove the destructive `state.write_model_text(&tab, translated)` path from
  `crates/mt-app/src/state/translation.rs`.
- Non-destructive **side-by-side bilingual reading view** and **Copy translated
  text** (clipboard copy that never mutates or dirties the source buffer) are
  the **only** translation output paths (per `PRODUCT.md`).
- Update existing translation state/UI tests that previously asserted in-place
  buffer replacement to assert non-destructive bilingual output and unmodified
  source text instead.

### 2. Block-Aligned Bilingual Model (`mt-core`)

- Build on `mt_core::document::block::Block` top-level spans and
  `mt_core::translate::segment` to produce paired source/translated block
  records (stable block index/ID, source byte range, verbatim/translatable
  segments, source Markdown slice, and translated Markdown text).
  - Default alignment anchors are **top-level blocks** (`Block` spans).
    Verbatim-only blocks (code fences, math blocks, diagrams, HTML, MDX,
    frontmatter) require no model call and pass through byte-identical.
- Keep `TranslationService` strictly provider-agnostic (`mt-core` never names a
  vendor). Reuse **only** the existing configured model endpoint behind
  `PreparedTranslation` / `TranslationService` plus deterministic test fakes;
  do **not** add an extra vendor catalog (e.g. DeepL).
- Bind every bilingual translation pass to `(tab_id, SourceSnapshot::revision)`
  so a late result for a modified or closed document is discarded rather than
  paired against stale blocks.

### 3. Content-Addressed Local SQLite Block Cache (`mt-core` + `mt-app`)

- **Storage engine & location:** SQLite via `rusqlite` (`features = ["bundled"]`)
  in WAL mode at `runtime_paths::data_dir()/translation-cache.db` (respecting
  absolute `MARKTURBO_DATA_DIR`, never inside user git repositories).
- **Schema & privacy boundary:**
  - Content-addressed primary key:
    `SHA-256(source_block_bytes, target_language, provider_or_model_fingerprint)`
    (lowercase hex or 32-byte blob).
  - Value column: **plaintext UTF-8** translated block Markdown in the per-user
    app-data directory (do **not** DPAPI-encrypt the translation cache).
  - Store **zero** workspace paths, **zero** file paths, and **zero**
    credentials anywhere in the database.
- **Retention, concurrency, and fail-safe rules:**
  - Defaults: **64 MiB** maximum database/entry byte cap and **30-day TTL**,
    with **LRU eviction** ordered by `last_used_at` (updated on cache hits) and
    expiry pruning of records older than 30 days.
  - Bounded `busy_timeout` with **fail-open cache-miss fallback** on lock
    contention: a locked or unavailable cache never blocks or fails a
    translation; it degrades to cache-miss cleanly with a content-free
    diagnostic/log.
  - **Corrupt-DB fail-safe:** if opening or querying the database detects
    corruption (`SQLITE_CORRUPT` / `SQLITE_NOTADB` / schema mismatch), delete
    the corrupt DB (and its `-wal`/`-shm` sidecars) and rebuild cleanly without
    crashing or losing document state.
- **Settings controls (`mt-core::settings` + `ui/settings.rs`):**
  - Add an opt-out toggle in Settings (`translation_cache_enabled`, default
    `true`; when disabled, perform zero cache reads/writes and do not create
    the DB file).
  - Add a one-click **Clear translation cache** control in Settings (with
    stable `.test_id(..)` and accessible label) that deletes cached entries /
    removes `translation-cache.db` and its WAL/SHM files cleanly.
- **Partial invalidation:** editing one paragraph invalidates only that
  block's content hash; all unchanged blocks serve immediately from cache with
  zero outbound bytes, and only uncached blocks enter the `TranslationRequest`
  and outbound consent disclosure.

### 4. Side-by-Side Bilingual Reading UI & Synced Scroll (`mt-app`)

- **Left-pane representation follows the active view mode:**
  - In **Preview** and **Full-Screen Reading** (`state/reading.rs` /
    `ui/reading.rs` / `ui/shell/stage.rs`): **rendered source Markdown** on the
    left, **rendered translated Markdown** on the right.
  - In **Split**: **editable source column** (`ui/document.rs`, kept mounted
    with its caret, selection, scroll, and undo history intact) on the left,
    **rendered translated preview** on the right (connecting cleanly into
    Goal 27).
  - In **Edit** mode, invoking bilingual translation opens the side-by-side
    bilingual surface without mutating the source buffer.
- **Synced block-anchor scroll alignment:**
  - Synchronize vertical scroll position between the left and right panes using
    paired top-level block anchors (interpolating within each block's height
    ratio so unequal English vs. CJK paragraph heights stay aligned).
  - Guard sync updates against reciprocal feedback loops / oscillation (e.g.
    one active scroll-leader guard per gesture/update) and honour
    `motion::reduced_motion()`.
- **Outbound consent, cancellation, and layers:**
  - If **every** translatable block hits the local cache, populate the
    bilingual right pane immediately with **zero** consent card, **zero**
    network calls, and **zero** `motion::Heat` glow.
  - If one or more blocks are uncached, prepare the immutable
    `PreparedTranslationRequest` containing **only** the uncached translatable
    segments and disclose the exact **uncached byte count**, **uncached block
    count** (and cached block count if helpful), target language, and endpoint
    identity in `ui/consent.rs` via `state/manifest.rs`.
  - Keep one global in-flight `RequestSlot` bound to origin tab and source
    revision; register bilingual close/cancel cleanly in `state/layer.rs`'s
    `LAYERS` stack (`Escape` cancels an in-flight translation first; closing
    the bilingual view leaves the source buffer untouched).
  - Emit `motion::Heat` only for active/arriving model translation output;
    never glow on cache hits or local scroll/copy actions.
- **Copy translated text:**
  - Expose an accessible Copy action (`.test_id(..)` + label) that copies the
    reassembled translated Markdown (preserving verbatim blocks byte-for-byte)
    without mutating or dirtying the source tab.
- **Dependencies & architecture invariants:**
  - Adding `rusqlite` (`features = ["bundled"]`) to workspace `Cargo.toml` /
    `crates/mt-core/Cargo.toml` with updated `Cargo.lock` and a clear
    dependency comment is pre-authorized by the 2026-12-15 owner decision.
  - Keep every new/modified hand-written source and test file `<= 999 LOC`,
    `mt.py arch-metrics` clean (`oversized_files: []`,
    `state_to_ui_refs: []`), `mt-core` UI-free, and all colors/fonts/durations
    sourced from `ui::tokens` and `ui::motion`.
- **Non-goals for Goal 26:** extra translation vendor adapters (e.g. DeepL),
  in-place document replacement, per-tab Undo/Redo or debounced large-file
  preview scheduling (Goal 27), local coding agent CLI editing (Goal 28), or
  live-desktop visual/scroll smoothness capture (Goal 29).
- **Reversible defaults:** Stop and report at once only if an irreversible or
  out-of-bounds decision arises (or if an unexpected dependency/platform build
  constraint blocks `rusqlite` bundled compilation). Otherwise take and report
  clean, reversible defaults (such as bilingual toggle shortcut/control
  placement, SQLite schema column names, and block-anchor interpolation
  details).

## Basis for Acceptance (Done when)

Every item below is verified headlessly during the run without human
intervention, and the final report pairs each item with its exact command and
result:

1. **Core bilingual block alignment & SQLite cache tests pass (`mt-core`):**
   - Lossless top-level block pairing across headings, lists, tables, fenced
     code, inline code, links, math, diagrams, and YAML frontmatter: verbatim
     spans remain byte-identical and reassembled translated Markdown preserves
     structure even against an adversarial fake `TranslationService`.
   - Content-addressed SQLite (`rusqlite` bundled, WAL mode) cache tests in an
     isolated temp `MARKTURBO_DATA_DIR` prove:
     - exact key derivation
       `SHA-256(source_block_bytes, target_language, provider_or_model_fingerprint)`
       and zero workspace/file paths or credentials in the SQLite file;
     - plaintext UTF-8 storage under `translation-cache.db` (never inside a
       workspace directory);
     - single-paragraph edit invalidates only the changed block — only that
       block is sent to the fake `TranslationService`, while unchanged blocks
       hit cache;
     - 64 MiB byte cap LRU eviction by `last_used_at` (verified with a
       configurable test cap + default-constant assertion) and 30-day TTL
       expiry pruning;
     - bounded `busy_timeout` fail-open cache-miss fallback under an active
       write lock;
     - corrupt-DB fail-safe delete + rebuild (writing garbage bytes to
       `translation-cache.db` recovers cleanly on next open/read/write);
     - opt-out disabled mode performs zero DB creation/reads/writes, and Clear
       removes cached rows/files cleanly.
   - Stale-revision rejection drops a translation result whose source snapshot
     changed while in flight.
2. **Headless bilingual UI, consent, scroll-sync & Settings tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests (selecting controls via stable `.test_id(..)`
     and accessible labels, with deterministic fake/loopback provider) prove:
     - invoking bilingual translation with uncached blocks opens `ui/consent.rs`
       disclosing exact uncached byte count, uncached block count, and endpoint
       identity; cancelling consent sends zero requests;
     - approving consent populates the right bilingual pane while leaving the
       source tab **byte-identical and clean** (`dirty == false`) — confirming
       in-place overwrite is retired;
     - re-opening or re-running bilingual translation on the same unchanged
       document serves 100% from cache with zero consent card, zero provider
       calls, and zero `Heat` emission;
     - editing one paragraph and re-translating discloses and sends only the
       modified block's bytes;
     - left pane follows the active view mode: rendered-vs-rendered in Preview
       and Full-Screen Reading (`state/reading.rs`), and editable source
       (retaining mounted editor state) vs. translated preview in Split;
     - Copy translated text copies the translated Markdown without dirtying or
       mutating the source tab;
     - block-anchor scroll sync maps positions accurately across unequal
       English/CJK block heights with zero oscillation/feedback loops and
       honours `motion::reduced_motion()`;
     - `Escape` cancels an in-flight translation cleanly and tab-switch
       isolation discards superseded results;
     - Settings cache opt-out toggle and one-click Clear control work end to
       end.
3. **Workspace & architecture gates pass:**
   - `uv run --locked --project .harness .harness/mt.py check ci` exits `0`
     (`GATE: PASS`), including
     `ui::motion::tests::ui_durations_and_beziers_are_tokenized`.
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` exits `0`
     with empty `oversized_files` and `state_to_ui_refs`.
   - Explicit physical line-count check over all added and modified
     hand-written source and test files confirms every file is `<= 999 LOC`.
   - `docs/architecture.md` slice map stays accurate for any added/updated
     translation UI or state modules.
4. **Deferred live-desktop verification recorded, not faked:**
   - Live-desktop visual polish and scroll-smoothness verification on Windows
     11 x64 are recorded as pending for Goal 29, never claimed from headless
     runs.
