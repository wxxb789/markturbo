# Goal 26 — Aligned Side-by-Side Bilingual Translation

Status: provisional — refine before activation

**Prerequisite:** [Goal 25](25-instruction-skill-discovery-and-fullscreen-reading.md) accepted (reading surface and instruction/skill discovery in place; full-screen reading mode available to host side-by-side reading if desired).

**Core Design:** [Goals 25–28 Core Design](../design/goals-25-28-core-design.md).

## Purpose & Intended Advance

Non-native English developers reviewing long `AGENTS.md`, `CLAUDE.md`, or
`SKILL.md` files need to read the authoritative English instructions alongside
a faithful translation without overwriting or losing sight of the exact source
text.

Today, MarkTurbo's `mt-core::translate` already performs lossless Markdown
segmentation (`Segment` — holding code fences, inline code, links, math, and
YAML frontmatter verbatim while translating prose) behind the synchronous
`TranslationService` trait, and `crates/mt-app/src/state/translation.rs` runs a
consent-gated provider request — **but** when a translation returns,
`state/translation.rs` calls `state.write_model_text(&tab, translated)` and
**replaces the active editor buffer in place**. There is no non-destructive
bilingual reading view, no paragraph/block alignment, no synced scrolling, and
no persistent translation cache.

After this goal ships, a developer can:

1. **Review any instruction or skill file in an aligned side-by-side bilingual
   view** — original Markdown on the left, translated reading view on the
   right — without mutating the source file or dirtying the buffer.
2. **Navigate effortlessly across long files** — scrolling or focusing a block
   on one side keeps the corresponding source/translated paragraph aligned on
   the other side, with code blocks, YAML frontmatter, and link targets
   preserved verbatim.
3. **Avoid redundant model calls via content-addressed caching and clean
   provider abstraction** — re-opening or editing one paragraph reuses cached
   translations for unchanged blocks and only re-translates changed segments
   after explicit consent.

## Intended Scope & Invariants

- **Block-aligned bilingual model (`mt-core`):**
  - Build on `mt_core::Block` (`mt_core::document::block::Block`) top-level
    spans and `mt_core::translate::segment` to produce paired
    source/translated block records (`BlockId` / source byte range +
    verbatim/translatable segments + translated Markdown text).
    - Note: `mt_core::document::block::Block` currently represents **top-level**
      Markdown blocks (so a multi-item list is one top-level block, not
      individual list-item spans). Default alignment anchors are therefore
      top-level blocks (`Block` spans); if finer per-list-item alignment is
      wanted later, it must be derived explicitly as a sub-span split rather
      than assumed from `Block`.
  - Keep `TranslationService` provider-agnostic (`mt-core` never names a
    vendor). Reuse the existing `PreparedTranslation` endpoint plus
    deterministic test fakes behind this boundary; per `PRODUCT.md:282-286`, do
    not expand the shipping provider catalog in Goal 26 unless an explicit
    owner-approved `PRODUCT.md` amendment authorizes it.
- **Content-addressed local translation cache (`mt-core`):**
  - Cache translated blocks locally keyed by `(source_block_sha256,
    target_language, provider_or_model_fingerprint)` with bounded disk/entry
    retention and atomic writes under `runtime_paths::data_dir()`, never inside
    the user's git repository.
  - Respect privacy invariants: cache is strictly local, opt-out or clearable
    from Settings, and stores no credentials or unrelated workspace paths.
  - Partial edits invalidate only the modified blocks; unchanged blocks hit
    cache immediately with zero outbound bytes.
- **Side-by-side bilingual UI (`mt-app`):**
  - Present original Markdown (left) and translated rendered view (right) as a
    non-destructive docked or stage reading mode that does not overwrite the
    source buffer.
  - Synchronize scroll/anchor alignment by block index/ratio across the two
    panes (handling unequal paragraph heights between English and CJK without
    feedback loops or jitter).
  - Preserve full outbound consent discipline: if every block hits the local
    cache, no consent card or network call is triggered; if uncached blocks
    need remote translation, disclose exact uncached byte count, block count,
    and endpoint identity in the existing consent card (`ui/consent.rs`),
    keeping one global in-flight `RequestSlot` bound to its origin tab and
    source revision.
  - Preserve all Afterglow invariants (`ui::tokens`, `ui::motion`, `Heat` only
    for active/arriving model output, `<= 999 LOC` per file, `mt.py
    arch-metrics` clean).

## Unresolved Choices — Refine Before Activation

Before flipping `Status:` to `ready`, settle these outcome choices (with
recommended defaults noted):

1. **Relationship to existing in-place `Translate` action:** Keep side-by-side
   bilingual view as the primary, non-destructive translation workflow and
   retire in-place whole-document buffer overwrite (aligning with
   `PRODUCT.md:282-286`'s explicit non-goal against whole-document
   replacement). Copying translated text to clipboard stays non-mutating.
   *(Recommended default: make non-destructive bilingual view + Copy the only
   translation output paths; do not offer whole-document Replace unless
   explicitly authorized by a `PRODUCT.md` amendment.)*
2. **Left-pane representation:** Rendered native Markdown on both sides (pure
   reading) vs. editable source on the left and translated preview on the right
   (connecting directly into Goal 27). *(Recommended default: allow switching
   or follow the active view mode, with rendered-vs-rendered in Preview/Full-Screen
   and source-vs-translated in Split.)*
3. **Cache persistence & privacy boundary:** Whether the local block cache is
   encrypted at rest on Windows (DPAPI, matching `mt-core::recovery`) or plain
   user-local app-data storage with explicit Clear in Settings, plus default
   size/TTL caps (e.g. 64 MiB / 30 days).
4. **Provider adapters beyond existing `PreparedTranslation`:** Confirm Goal 26
   ships solely with the existing configured model endpoint behind
   `TranslationService` (compliant with `PRODUCT.md:282-286`'s non-goal against
   expanding provider catalogs prematurely). Adding any additional vendor
   adapter (e.g. DeepL) is out of scope unless the owner amends `PRODUCT.md`
   first.

## Provisional Basis for Acceptance

Once refined to `ready`, completion will be verified headlessly with zero human
intervention via:

1. **`mt-core` unit/integration tests:**
   - Lossless block alignment across headings, lists, tables, code fences,
     inline code, links, math, and YAML frontmatter (verbatim spans remain
     byte-identical).
   - Content-addressed cache hit/miss, single-paragraph invalidation (only
     edited block sent to fake `TranslationService`), retention eviction, and
     corrupt-cache fail-safe recovery.
   - Stale-revision rejection when the document changes while a translation is
     in flight.
2. **`mt-app` `nsh_testing::Headless` tests:**
   - Triggering bilingual translation discloses exact uncached scope via the
     consent card, populates the right pane on approval without dirtying or
     mutating the source tab, and serves subsequent opens from cache with zero
     provider calls.
   - Scroll/block-anchor sync updates the paired pane's target position without
     oscillation, including under unequal English/CJK heights and reduced
     motion.
   - Cancellation (`Escape`) and tab-switch isolation drop superseded results
     cleanly.
3. **Workspace & architecture gates:**
   - `uv run --locked --project .harness .harness/mt.py check ci` passes
     (including `ui_durations_and_beziers_are_tokenized`).
   - `uv run --locked --project .harness .harness/mt.py arch-metrics` passes
     and an explicit physical line-count check confirms every touched/new file
     is `<= 999 LOC`.
   - Live-desktop visual/scroll smoothness checks remain deferred to the
     trailing Goals 25–28 live-desktop verification target (Goal 29).
