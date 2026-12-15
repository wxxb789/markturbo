//! Coalesced preview rebuilding: a typing burst becomes one parse.
//!
//! The native preview re-parses Markdown and renders diagrams. Doing that in
//! the keystroke's own `computed` would re-parse a 10,000-line document on
//! every character. Instead the mount and each text change only ask for a
//! rebuild: the mount parses once in place (the first preview has to be
//! there), and later changes wait [`motion::PREVIEW_REBUILD_MS`] before one
//! parse runs off the engine thread. Every request mints a
//! [`Tab::preview_generation`] ticket, so a parse that finishes after a newer
//! one is superseded never writes the preview.

use std::time::Duration;

use nsh_core::prelude::*;

use crate::{
    state::{AppState, Tab, Ticket},
    ui::motion,
};
use mt_core::settings::Language;

use super::preprocess::preprocess_markdown;

/// Ask for the preview to follow `tab`'s text: synchronously on the mount,
/// coalesced afterwards.
pub(super) fn attach(state: &AppState, tab: &Tab, language: Language) {
    let state = state.clone();
    let tab = tab.clone();
    let mounting = std::cell::Cell::new(true);
    effect(move || {
        let text = tab.text.get();
        if mounting.replace(false) {
            rebuild_now(&tab, text, language);
        } else {
            schedule(&state, &tab, text, language);
        }
    });
}

/// The first run of a freshly mounted preview: parse the current text now, so
/// opening Preview or Split never shows an empty page, then let later edits
/// coalesce.
fn rebuild_now(tab: &Tab, text: SharedString, language: Language) {
    if preview_is_current(tab, &text, language) {
        return;
    }
    cancel(tab);
    let ticket = tab.preview_generation.begin();
    let html = preprocess_markdown(&text, &tab.path, language);
    commit(tab, ticket, &text, language, html);
}

/// Wait for the rest of the typing burst, then parse this text once. A newer
/// request replaces this one's timer and ticket.
fn schedule(state: &AppState, tab: &Tab, text: SharedString, language: Language) {
    if preview_is_current(tab, &text, language) {
        // The burst ended back on the text already on screen. Nothing may
        // overwrite it while the user stops here.
        cancel(tab);
        tab.preview_generation.supersede();
        return;
    }
    cancel(tab);
    let ticket = tab.preview_generation.begin();
    let state = state.clone();
    let timer_tab = tab.clone();
    let timer = set_timeout(
        Duration::from_millis(motion::PREVIEW_REBUILD_MS),
        move || {
            let path = timer_tab.path.clone();
            let parse_text = text.clone();
            state.spawn_task(async move {
                let Ok(html) =
                    blocking(move || preprocess_markdown(&parse_text, &path, language)).await
                else {
                    return;
                };
                commit(&timer_tab, ticket, &text, language, html);
            });
        },
    );
    *tab.preview_timer.borrow_mut() = Some(timer);
}

fn cancel(tab: &Tab) {
    if let Some(timer) = tab.preview_timer.borrow_mut().take() {
        timer.cancel();
    }
}

fn preview_is_current(tab: &Tab, text: &SharedString, language: Language) -> bool {
    tab.preview_source
        .get_untracked()
        .as_ref()
        .is_some_and(|(source, built)| source == text && *built == language)
}

/// Write a finished parse into the preview if its ticket is still the newest.
/// Returns whether it landed; a superseded parse writes nothing.
pub(super) fn commit(
    tab: &Tab,
    ticket: Ticket,
    source: &SharedString,
    language: Language,
    html: String,
) -> bool {
    if !tab.preview_generation.accepts(ticket) {
        return false;
    }
    if !tab.preview_source.try_set(Some((source.clone(), language))) {
        return false;
    }
    let _ = tab.preview.try_set(SharedString::from(html));
    // The tab may have closed while the parse ran: a disposed counter is
    // skipped like the two writes above, never updated through a panic.
    if let Some(count) = untracked(|| tab.preview_rebuilds.try_get()) {
        let _ = tab.preview_rebuilds.try_set(count.saturating_add(1));
    }
    true
}
