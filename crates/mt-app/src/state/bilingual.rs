//! The non-destructive bilingual reading surface: paired source and translated
//! blocks, Copy, the local cache controls, and the synced anchor map.
//!
//! Nothing in this slice writes the source buffer. [`BilingualView::translated_markdown`]
//! is the only translated document a user can copy, and the source tab's text,
//! dirty flag and revision never move.

use std::collections::HashMap;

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
    pub source: SharedString,
    pub translated: Option<SharedString>,
    pub translatable: bool,
}

/// What the bilingual surface shows. Bound to the origin tab and the source
/// revision the request was prepared from.
#[derive(Clone, Debug, PartialEq)]
pub struct BilingualView {
    pub tab_id: u64,
    pub revision: u64,
    pub target: String,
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
    pub fn translated_count(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| block.translated.is_some())
            .count()
    }

    pub fn has_translation(&self) -> bool {
        self.blocks.iter().any(|block| block.translated.is_some())
    }

    /// This view with a completed model answer merged into its blocks.
    pub(crate) fn with_output(
        &self,
        blocks: Vec<BilingualBlockView>,
        markdown: String,
        awaiting: bool,
        model_output: bool,
        arrival: u64,
    ) -> Self {
        let mut next = self.clone();
        next.blocks = blocks;
        next.translated_markdown = SharedString::from(markdown);
        next.awaiting = awaiting;
        next.model_output = model_output;
        next.arrival = arrival;
        next.cache_hits = next
            .blocks
            .iter()
            .filter(|block| block.translatable && block.translated.is_some())
            .count();
        next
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
        self.bilingual.set(None);
        self.bilingual_scroll.reset();
        self.focus_editor();
    }

    /// Close the view when its origin tab closes, whatever becomes active.
    pub(super) fn close_bilingual_for_tab(&self, tab_id: u64) {
        let belongs = self
            .bilingual
            .with_untracked(|view| view.as_ref().is_some_and(|view| view.tab_id == tab_id));
        if belongs {
            self.bilingual.set(None);
            self.bilingual_scroll.reset();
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
            self.bilingual.set(None);
            self.bilingual_scroll.reset();
            self.abandon_translation();
            if self.pending_consent_kind_untracked() == Some(RequestKind::Translation) {
                self.take_pending_consent();
            }
        }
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
        self.bilingual_scroll
            .sync(side, offset, crate::ui::motion::reduced_motion())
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

    pub(crate) fn reset_bilingual_anchors(&self) {
        self.bilingual_scroll.reset();
    }

    pub(super) fn present_bilingual(
        &self,
        facts: BilingualFacts<'_>,
        document: &BilingualDocument,
        translated: &HashMap<usize, String>,
    ) {
        let view = self.bilingual.with_untracked(|current| {
            let arrival = current
                .as_ref()
                .filter(|_view| facts.model_output)
                .map_or(0, |view| view.arrival.wrapping_add(1));
            build_view(facts, document, translated, arrival)
        });
        self.bilingual.set(Some(view));
        self.reset_bilingual_anchors();
    }

    /// Merge a completed model answer into the open view when it is still the
    /// same tab and revision; otherwise the answer is stale and discarded.
    pub(super) fn apply_bilingual_output(
        &self,
        tab_id: u64,
        revision: u64,
        translated: &HashMap<usize, String>,
        document: &BilingualDocument,
        segment_count: usize,
    ) -> bool {
        let Some(current) = self.bilingual.get_untracked() else {
            return false;
        };
        if current.tab_id != tab_id || current.revision != revision {
            return false;
        }
        let blocks = pane_blocks(document, translated);
        let markdown = document.assemble(translated);
        let arrival = current.arrival.wrapping_add(1);
        let next = current.with_output(blocks, markdown, false, true, arrival);
        self.bilingual.set(Some(next));
        let _ = segment_count;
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
    let cache_hits = blocks
        .iter()
        .filter(|block| block.translatable && block.translated.is_some())
        .count();
    BilingualView {
        tab_id: facts.tab_id,
        revision: facts.revision,
        target: facts.target.to_owned(),
        blocks,
        translated_markdown: SharedString::from(document.assemble(translated)),
        awaiting: facts.awaiting,
        model_output: facts.model_output,
        arrival,
        uncached_blocks: facts.uncached_blocks,
        cache_hits,
    }
}

fn pane_blocks(
    document: &BilingualDocument,
    translated: &HashMap<usize, String>,
) -> Vec<BilingualBlockView> {
    document
        .blocks()
        .iter()
        .map(|block| pane_block(block, translated))
        .collect()
}

fn pane_block(block: &BilingualBlock, translated: &HashMap<usize, String>) -> BilingualBlockView {
    let translated = translated
        .get(&block.index)
        .cloned()
        .or_else(|| (!block.translatable).then(|| block.source.clone()));
    BilingualBlockView {
        index: block.index,
        source: SharedString::from(block.source.clone()),
        translated: translated.map(SharedString::from),
        translatable: block.translatable,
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
