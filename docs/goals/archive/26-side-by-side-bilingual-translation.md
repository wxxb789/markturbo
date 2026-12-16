# Goal 26 — Aligned Side-by-Side Bilingual Translation

Status: archived — merged in `2c1d8c9` (PR #155, 2026-12-16); functional live-desktop bilingual E2E & SQLite cache verified in [Goal 29 live-desktop evidence](../../goal-29-live-desktop-e2e.md); ≥60 Hz scroll-smoothness & motion polish tracked in [Goal 24](../24-gui-e2e-verification.md#6-deferred-60-hz-motion--frame-cost-checks-from-goals-2628)

**Prerequisite:** [Goal 25](25-instruction-skill-discovery-and-fullscreen-reading.md) merged (`09feeff`, PR #153 — unified `agent_artifacts::inventory` discovery and `state/reading.rs` / `ui/reading.rs` full-screen reading surface are in place).

**Core Design:** [Goals 25–28 Core Design](../../design/goals-25-28-core-design.md).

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
  absolute `MARKTURBO_DATA_DIR`).
  - **Git-worktree, symlink/junction & hard-link refusal:** before opening,
    creating, writing, or deleting the database, inspect both the target data
    directory **and** any existing `translation-cache.db`,
    `translation-cache.db-wal`, and `translation-cache.db-shm` files:
    - check `symlink_metadata` and canonical path resolution across symlinks,
      Windows junctions, and path aliases, walking ancestors for a `.git`
      directory or `.git` file;
    - check file link count and **reject hard links** (`nNumberOfLinks > 1`
      via `GetFileInformationByHandle` on Windows; `st_nlink > 1` on Unix) on
      the DB and `-wal`/`-shm` sidecars;
    - refuse fail-open with a content-free diagnostic (falling back to
      cache-miss without writing to or deleting redirected/hard-linked targets)
      if either the directory or any DB/sidecar resolves inside a Git worktree
      (including an explicit `MARKTURBO_DATA_DIR` override), redirects outside
      the verified data directory, or has link count `> 1`.
- **Cache key encoding & credential-lookup ordering:**
  - Compute an unambiguous, versioned, **length-prefixed** SHA-256 key (e.g.
    `u32` big-endian byte length before every field, plus a fixed schema-domain
    tag) over:
    1. provider wire format (`Provider::key()`),
    2. full normalized endpoint URL (`EndpointIdentity` scheme + host +
       effective port + normalized API base path),
    3. resolved model identifier (`ModelConfig` model name),
    4. normalized target language (`target_language`),
    5. exact `source_block_bytes`.
    No delimiter ambiguity is allowed, and switching either endpoint URL or
    model ID must produce a distinct key with zero cross-endpoint/cross-model
    collisions.
  - **Cache lookup before credential resolution:** refactor/split
    non-secret translation identity derivation (`ModelConfig` / endpoint URL +
    model ID) from credential vault/environment lookup in
    `crates/mt-core/src/translate/provider.rs` (`PreparedTranslation::from_settings`
    currently resolves credentials upfront). Look up all blocks in the local
    SQLite cache **first**; resolve credentials and construct
    `PreparedTranslation` **only** when at least one translatable block misses
    cache. A 100% cache-hit open must perform **zero credential vault reads**,
    **zero environment-key reads**, **zero consent prompts**, and **zero
    network calls** (and still works when no credential is configured).
  - **Value & privacy boundary:** value column stores **plaintext UTF-8**
    translated block Markdown in the per-user app-data directory (do **not**
    DPAPI-encrypt the translation cache). Store **zero** workspace paths,
    **zero** file paths, and **zero** credentials anywhere in the database.
- **Retention, exact disk metering, concurrency, and fail-safe rules:**
  - **Exact 64 MiB disk bound including pre-truncation WAL checkpoint peak:**
    meter actual on-disk footprint across `translation-cache.db` +
    `translation-cache.db-wal` + `translation-cache.db-shm` (default cap
    **64 MiB**, configurable for tests). Because a WAL checkpoint copies
    frames into the main DB file *before* truncating `-wal`, its transient
    pre-truncation peak (`current_db + wal_backfill_upper_bound + current_wal
    + current_shm`) can exceed the cap if triggered near 64 MiB:
    - set **both** `PRAGMA wal_autocheckpoint = 0` **and**
      `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` on **every** connection opened by the
      translation cache store (`rusqlite::Connection::set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)`):
      `PRAGMA wal_autocheckpoint = 0` alone does **not** disable SQLite's
      implicit checkpoint when the last connection closes, so both are
      mandatory to guarantee every checkpoint flows exclusively through the
      budgeted gate;
    - proactively reserve checkpoint headroom well below the cap (for example,
      enforcing a bounded WAL ceiling `wal_cap` and triggering budgeted
      checkpoint/eviction proactively while reserving at least
      `wal_backfill_upper_bound` / `2 * wal_cap` headroom below 64 MiB);
    - run an explicit budgeted `PRAGMA wal_checkpoint(TRUNCATE)` **only** when
      `current_db + wal_backfill_upper_bound + current_wal + current_shm <= cap`
      (followed by LRU eviction by `last_used_at` + `incremental_vacuum` with
      `auto_vacuum = INCREMENTAL` when room is still needed, avoiding any
      full `VACUUM` whose temporary copy could double footprint past the cap);
    - enforce a **conservative pre-write headroom check before every write or
      maintenance transaction** (inserts, LRU `last_used_at` touch updates, and
      eviction deletes — since all append WAL frames): if
      `current_db_wal_shm_bytes + conservative_txn_overhead` cannot leave the
      reserved checkpoint headroom (or if a **pinned WAL reader** prevents
      budgeted checkpoint/reclaim), **skip/degrade that write or LRU update
      fail-open** (emitting only a content-free diagnostic) before any
      unbudgeted growth can occur. Refuse to cache a single entry whose size +
      transaction/checkpoint headroom alone exceeds the cap.
  - **Exact 30-day TTL:** anchor expiry strictly to `last_used_at` (updated on
    cache hits); entries where `now - last_used_at > 30 days` are treated as
    expired misses on read and pruned during startup/write maintenance.
  - **Bounded `busy_timeout` + fail-open:** configure a bounded SQLite
    `busy_timeout`; any lock contention or I/O failure degrades cleanly to
    cache-miss without blocking or failing translation, emitting only a
    content-free diagnostic/log.
  - **Corrupt-DB fail-safe:** if opening or querying the database detects
    corruption (`SQLITE_CORRUPT` / `SQLITE_NOTADB` / schema mismatch), delete
    the corrupt DB (and its `-wal`/`-shm` sidecars) and rebuild cleanly without
    crashing or losing document state.
  - **Serialized Clear/disable generation fencing against in-flight backfills:**
    maintain a monotonic cache epoch/generation counter protected by the same
    store-level serialization mutex/lock that guards SQLite write transactions
    and `Clear`/disable file deletion. Capture the epoch before starting an
    outbound translation; when the response returns, acquire the store mutex,
    re-check `translation_cache_enabled == true` **and**
    `current_epoch == captured_epoch`, and execute the SQLite backfill write
    transaction **atomically under that single serialized boundary** (so a
    concurrent `Clear` or disable can never interleave between the epoch check
    and commit, and can never leave post-Clear rows behind).
- **Settings controls (`mt-core::settings` + `ui/settings.rs`):**
  - Add an opt-out toggle in Settings (`translation_cache_enabled`, default
    `true`; when disabled, perform zero cache reads/writes, increment the cache
    epoch, and do not create the DB file).
  - Add a one-click **Clear translation cache** control in Settings (with
    stable `.test_id(..)` and accessible label) that increments the cache epoch
    and removes `translation-cache.db` and its `-wal`/`-shm` files cleanly.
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
    credential lookup, **zero** network calls, and **zero** `motion::Heat` glow.
  - If one or more blocks are uncached, prepare the immutable
    `PreparedTranslationRequest` containing **only** the uncached translatable
    segments and disclose the exact **uncached translatable segment byte
    count** (counting only the actual prose `Segment` bytes leaving the device,
    excluding verbatim code/frontmatter/link-target bytes), **uncached block
    count**, target language, and endpoint identity in `ui/consent.rs` via
    `state/manifest.rs`.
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
     - unambiguous length-prefixed SHA-256 key derivation over
       `(provider_wire_format, normalized_endpoint_url, resolved_model_id,
       target_language, source_block_bytes)`, with explicit collision/isolation
       tests proving switching endpoint URL or model ID misses cache cleanly
       and proving zero workspace/file paths or credentials appear in the
       SQLite file;
     - plaintext UTF-8 storage under `translation-cache.db` (never inside a
       workspace directory), plus explicit **Git-worktree, symlink & hard-link
       refusal tests**:
       1. passing `MARKTURBO_DATA_DIR` inside a Git repo/worktree (and via a
          directory symlink/junction into a Git repo), asserting zero DB files
          are created while translation degrades fail-open to cache-miss;
       2. pre-placing a **file-level symlink** at `translation-cache.db` (and
          `-wal`/`-shm` sidecars) pointing into a Git repo or outside the
          verified data dir, asserting cache open/write/Clear refuses fail-open
          without writing to or deleting the target;
       3. pre-placing a **hard link** (`nNumberOfLinks > 1` / `st_nlink > 1`)
          at `translation-cache.db` or a `-wal`/`-shm` sidecar, asserting cache
          open/write/Clear refuses fail-open without modifying or deleting the
          linked file;
     - **cache-before-credentials test:** 100% cache-hit translation succeeds
       with an unconfigured / failing `CredentialVault` and zero credential
       lookups;
     - single-paragraph edit invalidates only the changed block — only that
       block is sent to the fake `TranslationService`, while unchanged blocks
       hit cache;
     - actual on-disk footprint (`db + -wal + -shm`) bounded at or below cap
       after LRU eviction by `last_used_at` + WAL checkpoint/truncate + space
       reclamation (verified with a configurable test cap + 64 MiB default
       constant assertion), single oversized-entry refusal, and 30-day
      `last_used_at` TTL expiry pruning, plus:
      - a **pre-truncation checkpoint peak test** that explicitly observes
        transient `db + -wal + -shm` size *during* checkpointing (before `-wal`
        truncation completes, with `PRAGMA wal_autocheckpoint = 0` and
        `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` verified)
        and proves even the pre-truncation peak never exceeds the configured
        cap;
      - a **no-checkpoint-on-close test** (with negative control) that writes
        WAL frames, closes the **last** SQLite connection, and asserts:
        (a) main `translation-cache.db` bytes are **byte-identical** before
        and after closing the last connection (catching equal-size in-place
        page backfill as well as growth), (b) the committed WAL frames remain
        present in `translation-cache.db-wal`, and (c) a negative control test
        omitting `SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE` (with
        `PRAGMA wal_autocheckpoint = 0` still set) **fails** that assertion;
      - a **pinned-WAL-reader headroom cap test** starting from a below-cap DB
        where the next insert or LRU `last_used_at` update transaction would
        exceed the cap (or its reserved checkpoint headroom) under an active
       pinned read transaction and proving the write degrades fail-open
       *before* `db + -wal + -shm` ever exceeds the configured cap;
     - bounded `busy_timeout` fail-open cache-miss fallback under an active
       write lock;
     - corrupt-DB fail-safe delete + rebuild (writing garbage bytes to
       `translation-cache.db` recovers cleanly on next open/read/write);
     - **Serialized Clear/disable in-flight backfill race test:** triggering
       Clear or disabling `translation_cache_enabled` while a translation is in
       flight — including an explicit interleaving test attempting Clear
       between epoch check and SQLite write commit — proves serialization holds
       and zero entries are backfilled into `translation-cache.db` after Clear;
     - opt-out disabled mode performs zero DB creation/reads/writes, and Clear
       removes cached rows/files cleanly.
   - Stale-revision rejection drops a translation result whose source snapshot
     changed while in flight.
2. **Headless bilingual UI, consent, scroll-sync & Settings tests pass (`mt-app`):**
   - `nsh_testing::Headless` tests (selecting controls via stable `.test_id(..)`
     and accessible labels, with deterministic fake/loopback provider) prove:
     - invoking bilingual translation with uncached blocks opens `ui/consent.rs`
       disclosing exact **uncached translatable segment byte count** (matching
       sum of translatable prose segment bytes, excluding verbatim code/math/
       frontmatter bytes), uncached block count, and endpoint identity;
       cancelling consent sends zero requests;
     - approving consent populates the right bilingual pane while leaving the
       source tab **byte-identical and clean** (`dirty == false`) — confirming
       in-place overwrite is retired;
     - re-opening or re-running bilingual translation on the same unchanged
       document serves 100% from cache with zero credential lookups, zero
       consent card, zero provider calls, and zero `Heat` emission;
     - editing one paragraph and re-translating discloses and sends only the
       modified block's translatable segment bytes;
     - switching configured model or endpoint URL isolates cache entries and
       discloses uncached blocks for the new identity;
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
       end, including blocking backfill from an already in-flight translation.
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
