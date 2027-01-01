use mt_core::settings::Language;
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    i18n::{self, Key},
    state::{AppState, RevisionHunkView, StatusKind, StatusSurface},
    ui::{
        review,
        revision::{self, copy::S},
        tokens,
    },
};

const DIGEST_CHARS: usize = 72;

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Revision>();
    revision::heat::register(registry);
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RevisionRow {
    pub ordinal: u32,
    pub number: String,
    pub label: String,
    pub digest: String,
    pub decision: Option<bool>,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RevisionProposalModel {
    pub decision: Option<String>,
    pub rationale: String,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub blocked: bool,
    pub accept_disabled: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RevisionModel {
    pub foreign: bool,
    pub status: Option<String>,
    pub status_error: bool,
    pub discarded: Option<String>,
    pub busy: bool,
    pub rows: Vec<RevisionRow>,
    pub docked: Option<u32>,
    pub proposal: Option<RevisionProposalModel>,
    pub decided: String,
    pub has_decisions: bool,
    pub remaining: Option<String>,
    pub all_decided: bool,
    pub stale: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RevisionStrings {
    pub other_document: String,
    pub review_again: String,
    pub dismiss: String,
    pub revising: String,
    pub cancel: String,
    pub proposed: String,
    pub cannot_apply: String,
    pub accept: String,
    pub reject: String,
    pub undo: String,
    pub done: String,
    pub copy: String,
    pub close: String,
    pub move_hint: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct RevisionMetrics {
    pub type_source: f32,
    pub type_source_line: f32,
    pub hunk_view_max_h: f32,
}

#[module]
pub struct Revision;

#[module]
impl Revision {
    pub fn metrics() -> RevisionMetrics {
        RevisionMetrics {
            type_source: tokens::TYPE_SOURCE,
            type_source_line: tokens::TYPE_SOURCE_LINE,
            // The docked hunk scrolls past this, so `Accept` stays pinned.
            hunk_view_max_h: 360.0,
        }
    }

    pub fn model(_cx: &mut ModuleCx) -> Memo<RevisionModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<RevisionStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn review_again(_cx: &mut ModuleCx) {
        crate::host::state().start_review();
    }

    /// Consume the outcome text so a repeated identical failure opens the field
    /// again.
    pub fn dismiss(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.revision_status.set(None);
        state.revision_not_applied.set(0);
        state.focus_editor();
    }

    pub fn cancel(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        review::cancel_active_revision(&state);
        state.focus_editor();
    }

    pub fn decide(accepted: bool, _cx: &mut ModuleCx) {
        let heat = revision::revision_heat().get_untracked().0;
        revision::decide(&crate::host::state(), &heat, accepted);
    }

    pub fn move_to(index: u32, _cx: &mut ModuleCx) {
        crate::host::state().revision_move_to(index as usize);
    }

    pub fn undo(_cx: &mut ModuleCx) {
        crate::host::state().revision_undo();
    }

    pub fn done(_cx: &mut ModuleCx) {
        crate::host::state().revision_done();
    }

    pub fn copy_approved(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(text) = state.revision_approved_text() {
            let language = state.settings.get_untracked().language;
            drop(set_clipboard_text(text.to_string()));
            state.notify_at(
                StatusSurface::Review,
                StatusKind::Success,
                S::Copied.text(language),
            );
        }
    }

    pub fn close(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.close_review();
        state.focus_editor();
    }
}

fn model(state: &AppState) -> RevisionModel {
    let language = state.settings.get().language;
    let hunks = state.revision_hunks.get();
    let now = state.revision_decisions.get();
    let stale = state.revision_is_stale();
    let (decided, all) = now.counts(&hunks);
    let docked = now.docked(&hunks);
    let not_applied = state.revision_not_applied.get();
    RevisionModel {
        foreign: !hunks.is_empty() && stale,
        status: state.revision_status.get().map(|status| status.to_string()),
        status_error: state.revision_status_error.get(),
        discarded: (not_applied > 0).then(|| S::NotApplied(not_applied).text(language)),
        busy: state.revision_busy(),
        rows: hunks
            .iter()
            .map(|hunk| row(hunk, now.decision(hunk.change_id), language))
            .collect(),
        docked: docked.map(|index| index as u32),
        proposal: docked.and_then(|index| hunks.get(index)).map(|hunk| {
            let blocked = !hunk.accepted.get() && state.revision_hunk_part_changed(hunk.ordinal);
            RevisionProposalModel {
                decision: now.decision(hunk.change_id).map(|accepted| {
                    if accepted { S::Accepted } else { S::Rejected }.text(language)
                }),
                rationale: hunk.rationale.clone(),
                before: hunk.before.lines().map(str::to_owned).collect(),
                after: hunk.after.lines().map(str::to_owned).collect(),
                blocked,
                accept_disabled: stale || blocked,
            }
        }),
        decided: S::Decided(decided, all).text(language),
        has_decisions: now.has_decisions(),
        remaining: (decided < all).then(|| S::NotApplied(all - decided).text(language)),
        all_decided: decided == all,
        stale,
    }
}

fn row(hunk: &RevisionHunkView, decision: Option<bool>, language: Language) -> RevisionRow {
    let line = digest(&hunk.rationale, DIGEST_CHARS);
    RevisionRow {
        ordinal: hunk.ordinal as u32,
        number: (hunk.ordinal + 1).to_string(),
        label: S::Hunk(hunk.ordinal + 1).text(language),
        digest: match decision {
            None => line,
            Some(true) => format!("{line} · {}", S::Accepted.text(language)),
            Some(false) => format!("{line} · {}", S::Rejected.text(language)),
        },
        decision,
    }
}

fn digest(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

fn strings(language: Language) -> RevisionStrings {
    RevisionStrings {
        other_document: S::OtherDocument.text(language),
        review_again: S::ReviewAgain.text(language),
        dismiss: S::Dismiss.text(language),
        revising: i18n::t(language, Key::Revising).to_owned(),
        cancel: i18n::t(language, Key::Cancel).to_owned(),
        proposed: S::Proposed.text(language),
        cannot_apply: S::CannotApply.text(language),
        accept: S::Accept.text(language),
        reject: S::Reject.text(language),
        undo: S::Undo.text(language),
        done: S::Done.text(language),
        copy: S::Copy.text(language),
        close: i18n::t(language, Key::Close).to_owned(),
        move_hint: S::Move.text(language),
    }
}
