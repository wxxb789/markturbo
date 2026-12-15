//! The non-destructive bilingual reading surface: paired source and translated
//! blocks, Copy, the local cache controls, and the synced anchor map.
//!
//! Nothing in this slice writes the source buffer. [`BilingualView::translated_markdown`]
//! is the only translated document a user can copy, and the source tab's text,
//! dirty flag and revision never move.

use std::collections::HashMap;

use mt_core::editing::changed_span;
use mt_core::translate::{
    bilingual::{BilingualBlock, BilingualDocument},
    cache::TranslationCache,
};

use super::*;

mod scroll;

pub(crate) use scroll::{BilingualScroll, BilingualSide};

/// One row of the bilingual view: its exact source Markdown and, when it has
/// one, the translated Markdown for the same top-level block.
#[derive(Clone, Debug, PartialEq)]
pub struct BilingualBlockView {
    pub index: usize,
    /// Source line (from 0) where this block starts, for editor alignment.
    pub line: u32,
    /// The block's byte range in [`BilingualView::source`] as last seen.
    pub range: std::ops::Range<usize>,
    pub source: SharedString,
    pub translated: Option<SharedString>,
    pub translatable: bool,
    /// A manual edit changed this block's source bytes: its translation no
    /// longer describes the buffer, until the pane is rebuilt.
    pub stale: bool,
}

/// What the bilingual surface shows. Bound to the origin tab and the source
/// revision the request was prepared from.
#[derive(Clone, Debug, PartialEq)]
pub struct BilingualView {
    pub tab_id: u64,
    pub revision: u64,
    pub target: String,
    /// The source the blocks were placed in, as last observed: the range
    /// every edit is diffed against.
    pub source: SharedString,
    pub blocks: Vec<BilingualBlockView>,
    /// The full translated Markdown, verbatim blocks preserved.
    pub translated_markdown: SharedString,
    /// Uncached blocks are still with the model.
    pub awaiting: bool,
    /// Model bytes arrived for this view: the only heat source.
    pub model_output: bool,
    /// A generation for an arriving model answer, so one answer ignites once.
    pub arrival: u64,
    pub uncached_blocks: usize,
    pub cache_hits: usize,
}

impl BilingualView {
    pub fn has_translation(&self) -> bool {
        self.blocks.iter().any(|block| block.translated.is_some())
    }

    fn with_output(
        &self,
        blocks: Vec<BilingualBlockView>,
        markdown: String,
        awaiting: bool,
        model_output: bool,
        arrival: u64,
        target: &str,
    ) -> Self {
        let mut next = self.clone();
        next.translated_markdown = SharedString::from(markdown);
        next.awaiting = awaiting;
        next.model_output = model_output;
        next.arrival = arrival;
        next.target = target.to_owned();
        next.cache_hits = translated_block_count(&blocks);
        next.blocks = blocks;
        next
    }

    /// Follow a manual edit: the blocks the changed bytes touch go stale,
    /// the blocks after it move with the text, and untouched blocks keep
    /// their translation. Pure byte work: no request, no parse, no render.
    fn observe_source(&mut self, current: &SharedString) {
        if self.source.as_str() == current.as_str() {
            return;
        }
        let Some((start, old_end, new_end)) = changed_span(&self.source, current) else {
            return;
        };
        let old_len = self.source.len();
        for block in &mut self.blocks {
            let end = block.range.end;
            let touched = if old_end > start {
                block.range.start < old_end && end > start
            } else {
                (block.range.start <= start && start < end) || (start == old_len && end == old_len)
            };
            if touched {
                block.stale = true;
            } else if block.range.start >= old_end {
                block.range = (block.range.start - old_end + new_end)..(end - old_end + new_end);
            }
        }
        self.source = current.clone();
    }
}

impl AppState {
    pub fn bilingual_open(&self) -> bool {
        self.bilingual.with(|view| view.is_some())
    }

    pub fn bilingual_view(&self) -> Option<BilingualView> {
        self.bilingual.get()
    }

    /// Whether the active tab and pane want rendered source on the left.
    pub fn bilingual_rendered_source(&self) -> bool {
        self.active_tab().is_some_and(|tab| {
            tab.pane.get().view() == View::Preview || self.fullscreen_reading.get()
        })
    }

    /// The translated Markdown on screen, or empty when none is shown.
    pub fn bilingual_text(&self) -> Option<String> {
        self.bilingual.with_untracked(|view| {
            view.as_ref()
                .map(|view| view.translated_markdown.to_string())
        })
    }

    /// Copy the assembled translated Markdown. The source buffer is never read
    /// for writing, so a Copy cannot dirty the tab.
    pub fn copy_bilingual(&self) -> bool {
        let Some(text) = self.bilingual_text().filter(|text| !text.is_empty()) else {
            return false;
        };
        drop(set_clipboard_text(text));
        self.notify_at(
            StatusSurface::Editor,
            StatusKind::Success,
            crate::i18n::t(
                self.settings.get_untracked().language,
                crate::i18n::Key::BilingualCopied,
            ),
        );
        true
    }

    pub fn close_bilingual(&self) {
        if self.translation_request.in_flight() {
            self.abandon_translation();
        }
        self.clear_bilingual_surface();
        self.focus_editor();
    }

    /// Close the view when its origin tab closes, whatever becomes active.
    pub(super) fn close_bilingual_for_tab(&self, tab_id: u64) {
        let belongs = self
            .bilingual
            .with_untracked(|view| view.as_ref().is_some_and(|view| view.tab_id == tab_id));
        if belongs {
            self.clear_bilingual_surface();
            if self.translation_request.in_flight() {
                self.abandon_translation();
            }
        }
    }

    /// A tab switch or close: the view belongs to its origin, so another tab
    /// never inherits it and an in-flight answer is withdrawn silently.
    pub(super) fn abandon_bilingual_for(&self, tab_id: u64) {
        let belongs_to_other = self
            .bilingual
            .with_untracked(|view| view.as_ref().is_some_and(|view| view.tab_id != tab_id));
        if belongs_to_other {
            self.clear_bilingual_surface();
            self.abandon_translation();
            if self.pending_consent_kind_untracked() == Some(RequestKind::Translation) {
                self.take_pending_consent();
            }
        }
    }

    pub(super) fn clear_bilingual_surface(&self) {
        self.bilingual.set(None);
        self.bilingual_scroll.reset();
        self.bilingual_right_target.set(None);
        self.bilingual_right_offset.set(0.0);
        self.bilingual_right_view.set(None);
        self.bilingual_editor_echo.set(false);
    }

    /// Mark the open bilingual view's blocks whose source bytes a manual
    /// edit changed stale. Only the view's own tab is followed; the work is
    /// one byte diff, so keystrokes never wait on a request or a parse.
    pub(super) fn mark_bilingual_stale(&self, tab_id: u64) {
        let Some(tab) = self.tab_untracked(tab_id) else {
            return;
        };
        let text = tab.text.get_untracked();
        let follows = self.bilingual.with_untracked(|slot| {
            slot.as_ref()
                .is_some_and(|view| view.tab_id == tab_id && view.source.as_str() != text.as_str())
        });
        if !follows {
            return;
        }
        self.bilingual.update(|slot| {
            let Some(view) = slot.as_mut() else {
                return;
            };
            if view.tab_id == tab_id {
                view.observe_source(&text);
            }
        });
    }

    fn abandon_translation(&self) {
        if let Some(cancelled) = self.translation_request.cancel_token() {
            cancelled.store(true, Ordering::Release);
        }
    }

    /// The one cache instance, opened lazily. Disabled caches still exist so
    /// their epoch fences a backfill, but they never touch the filesystem.
    pub(crate) fn translation_cache(&self) -> TranslationCache {
        if let Some(cache) = self.translation_cache.borrow().as_ref() {
            return cache.clone();
        }
        let enabled = self.settings.get_untracked().translation_cache_enabled;
        let cache = TranslationCache::open(enabled);
        *self.translation_cache.borrow_mut() = Some(cache.clone());
        cache
    }

    /// Install a caller-owned cache. Tests use a `TempDir` so a headless run
    /// never reads or clears the real per-user cache.
    #[cfg(test)]
    pub(crate) fn install_translation_cache_for_test(&self, cache: TranslationCache) {
        *self.translation_cache.borrow_mut() = Some(cache);
    }

    pub fn set_translation_cache_enabled(&self, enabled: bool) {
        self.settings
            .update(|settings| settings.translation_cache_enabled = enabled);
        self.translation_cache().set_enabled(enabled);
        self.save_settings_quietly();
    }

    /// Clear the local cache and report the outcome in Settings.
    pub fn clear_translation_cache(&self) -> bool {
        let cleared = self.translation_cache().clear();
        let language = self.settings.get_untracked().language;
        self.notify_at(
            StatusSurface::Settings,
            if cleared {
                StatusKind::Success
            } else {
                StatusKind::Error
            },
            crate::i18n::t(
                language,
                if cleared {
                    crate::i18n::Key::TranslationCacheCleared
                } else {
                    crate::i18n::Key::TranslationCacheClearFailed
                },
            ),
        );
        cleared
    }

    /// Record one pane's scroll and return the other pane's target offset.
    pub(crate) fn sync_bilingual_scroll(
        &self,
        side: BilingualSide,
        offset: f32,
    ) -> Option<(BilingualSide, f32, bool)> {
        if side == BilingualSide::Right && !self.bilingual_rendered_source() {
            self.bilingual_right_offset.set(offset);
            if let Some(target) = self.bilingual_right_target.get() {
                if (offset - target).abs() <= 1.0 {
                    self.bilingual_right_target.set(None);
                }
                return None;
            }
            let lines = self.bilingual_lines()?;
            let line =
                self.bilingual_scroll
                    .line_at_offset(offset, &lines, BilingualSide::Right)?;
            self.scroll_editor_to_line(line);
            return None;
        }
        self.bilingual_scroll
            .sync(side, offset, crate::ui::motion::reduced_motion())
    }

    /// The editor's visible source line leads the translated pane in Split
    /// and Edit. The programmatic right-pane scroll is consumed once by
    /// [`Self::sync_bilingual_scroll`], so the pair cannot drive each other.
    pub(crate) fn sync_bilingual_editor_scroll(&self, line: u32) {
        #[cfg(test)]
        self.bilingual_editor_line.set(line);
        if self.bilingual_editor_echo.replace(false) || self.bilingual_rendered_source() {
            return;
        }
        let Some(lines) = self.bilingual_lines() else {
            return;
        };
        let Some((_, target, animated)) = self.bilingual_scroll.sync_editor_line(
            line,
            &lines,
            BilingualSide::Right,
            crate::ui::motion::reduced_motion(),
        ) else {
            return;
        };
        if let Some(view) = self.bilingual_right_view.get() {
            if (target - self.bilingual_right_offset.get()).abs() <= 1.0 {
                return;
            }
            self.bilingual_right_target.set(Some(target));
            view.scroll_to_offset(Points(target), animated);
        }
    }

    fn bilingual_lines(&self) -> Option<Vec<u32>> {
        let view = self.bilingual.get_untracked()?;
        Some(view.blocks.iter().map(|block| block.line).collect())
    }

    fn scroll_editor_to_line(&self, line: u32) {
        let Some((tab, editor)) = self.mounted_source_editor() else {
            return;
        };
        if self
            .bilingual
            .get_untracked()
            .is_none_or(|view| view.tab_id != tab)
        {
            return;
        }
        let Some(api) = editor.api::<EditorApi>() else {
            return;
        };
        if api.visible_range().start.line == line {
            return;
        }
        self.bilingual_editor_echo.set(true);
        api.scroll_to_line(line);
    }

    pub(crate) fn attach_bilingual_right(&self, view: ElementRef) {
        self.bilingual_right_view.set(Some(view));
    }

    pub(crate) fn record_bilingual_anchor(
        &self,
        side: BilingualSide,
        index: usize,
        start: f32,
        height: f32,
    ) {
        self.bilingual_scroll
            .record_anchor(side, index, start, height);
    }

    pub(super) fn present_bilingual(
        &self,
        facts: BilingualFacts<'_>,
        document: &BilingualDocument,
        translated: &HashMap<usize, String>,
    ) {
        let view = self.bilingual.with_untracked(|current| {
            let arrival = if facts.model_output {
                current
                    .as_ref()
                    .map_or(1, |view| view.arrival.saturating_add(1).max(1))
            } else {
                0
            };
            build_view(facts, document, translated, arrival)
        });
        self.bilingual.set(Some(view));
        self.bilingual_scroll.reset();
        self.bilingual_right_target.set(None);
    }

    /// Merge a completed model answer into the open view when it is still the
    /// same tab and revision; otherwise the answer is stale and discarded.
    pub(super) fn apply_bilingual_output(
        &self,
        tab_id: u64,
        revision: u64,
        target: &str,
        translated: &HashMap<usize, String>,
        document: &BilingualDocument,
    ) -> bool {
        let Some(current) = self.bilingual.get_untracked() else {
            return false;
        };
        if current.tab_id != tab_id || current.revision != revision {
            return false;
        }
        let blocks = pane_blocks(document, translated);
        let markdown = document.assemble(translated);
        let arrival = current.arrival.saturating_add(1).max(1);
        let next = current.with_output(blocks, markdown, false, true, arrival, target);
        self.bilingual.set(Some(next));
        true
    }
}

/// The request facts one bilingual view is bound to.
pub(crate) struct BilingualFacts<'a> {
    pub(crate) tab_id: u64,
    pub(crate) revision: u64,
    pub(crate) target: &'a str,
    pub(crate) awaiting: bool,
    pub(crate) model_output: bool,
    pub(crate) uncached_blocks: usize,
}

fn build_view(
    facts: BilingualFacts<'_>,
    document: &BilingualDocument,
    translated: &HashMap<usize, String>,
    arrival: u64,
) -> BilingualView {
    let blocks = pane_blocks(document, translated);
    let cache_hits = translated_block_count(&blocks);
    BilingualView {
        tab_id: facts.tab_id,
        revision: facts.revision,
        target: facts.target.to_owned(),
        source: SharedString::from(document.source().to_owned()),
        blocks,
        translated_markdown: SharedString::from(document.assemble(translated)),
        awaiting: facts.awaiting,
        model_output: facts.model_output,
        arrival,
        uncached_blocks: facts.uncached_blocks,
        cache_hits,
    }
}

fn translated_block_count(blocks: &[BilingualBlockView]) -> usize {
    blocks
        .iter()
        .filter(|block| block.translatable && block.translated.is_some())
        .count()
}

fn pane_blocks(
    document: &BilingualDocument,
    translated: &HashMap<usize, String>,
) -> Vec<BilingualBlockView> {
    let source = document.source();
    document
        .blocks()
        .iter()
        .map(|block| {
            let line = source
                .as_bytes()
                .get(..block.range.start)
                .map_or(0, |prefix| {
                    prefix.iter().filter(|byte| **byte == b'\n').count()
                });
            pane_block(block, translated, u32::try_from(line).unwrap_or(u32::MAX))
        })
        .collect()
}

fn pane_block(
    block: &BilingualBlock,
    translated: &HashMap<usize, String>,
    line: u32,
) -> BilingualBlockView {
    let translated = translated
        .get(&block.index)
        .cloned()
        .or_else(|| (!block.translatable).then(|| block.source.clone()));
    BilingualBlockView {
        index: block.index,
        line,
        range: block.range.clone(),
        source: SharedString::from(block.source.clone()),
        translated: translated.map(SharedString::from),
        translatable: block.translatable,
        stale: false,
    }
}

/// A fake translation service for a headless run, installed by a test.
#[cfg(test)]
pub(crate) fn set_translation_service_for_test(
    state: &AppState,
    service: Option<std::sync::Arc<dyn mt_core::translate::TranslationService>>,
) {
    *state.translation_fake.borrow_mut() = service;
}

#[cfg(test)]
pub(crate) fn translation_service_for_test(
    state: &AppState,
) -> Option<std::sync::Arc<dyn mt_core::translate::TranslationService>> {
    state.translation_fake.borrow().clone()
}
