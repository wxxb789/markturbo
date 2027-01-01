//! Owner lane: review.
//!
//! The review field's Rust side: which question is current, the answer, skip
//! and reopen transitions, and the heated model text. `app/review/` draws the
//! field; `review_session` owns UI session state and emitter heat handles
//! across rebuilds; `glow` draws the matching column highlights.

use mt_core::review::ArtifactLens;
use nsh_core::prelude::*;

use crate::{
    host::slot_with,
    state::{AppState, ReviewQuestionView, ReviewView, Tab},
    ui::{glow, motion::Heat, tokens::SPACE_5},
};

pub(crate) mod heat;
#[path = "review_copy.rs"]
pub(crate) mod review_copy;
#[path = "review_session.rs"]
mod review_session;

pub(crate) use review_session::*;

/// The review field: the place, its effects and its keys. `app/review` draws
/// what is in it.
pub fn field(state: AppState) -> impl IntoElement {
    let session = session();
    observe(&state, session);
    loading_hint(&state, session);
    keys(&state, session);
    // The lens is read once per mount: a result arriving later keeps it.
    mounted_lens().set(MountedLens(
        state
            .review_view
            .get_untracked()
            .and_then(|view| reviewed_tab(&state, &view))
            .map(|tab| ArtifactLens::infer_from_path(&tab.path))
            .unwrap_or_else(ArtifactLens::default_lens),
    ));
    view()
        .test_id("review-field")
        .w_full()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .pt(px(SPACE_5))
        .child(slot_with("review", |place| {
            place.w_full().flex_col().flex_1().min_h(px(0.0))
        }))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct MountedLens(pub(crate) ArtifactLens);

impl Default for MountedLens {
    fn default() -> Self {
        Self(ArtifactLens::default_lens())
    }
}

pub(crate) fn mounted_lens() -> Signal<MountedLens> {
    global::<MountedLens>()
}

/// The tab a review belongs to, read untracked so renders do not rebuild on
/// keystrokes in other documents.
pub(crate) fn reviewed_tab(state: &AppState, review: &ReviewView) -> Option<Tab> {
    let id = review.tab_id?;
    state
        .tabs
        .get_untracked()
        .iter()
        .find(|tab| tab.id == id)
        .cloned()
}

/// Question ordinals in display order: priority first (Critical down), then the
/// model's own order.
pub(crate) fn priority_order(questions: &[ReviewQuestionView]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..questions.len()).collect();
    order.sort_by_key(|index| (questions[*index].priority, *index));
    order
}

/// First question in display order that is neither answered nor skipped.
pub(crate) fn current_question(session: &Session, order: &[usize]) -> Option<usize> {
    order
        .iter()
        .copied()
        .find(|index| !session.answered.contains(index) && !session.skipped.contains(index))
}

fn question_heat(emitters: &Emitters, order: &[usize], index: usize) -> Heat {
    order
        .iter()
        .position(|slot| *slot == index)
        .and_then(|slot| emitters.questions.get(slot).cloned())
        .unwrap_or_default()
}

pub(crate) fn reopen_question(session: Signal<Session>, order: &[usize], index: usize) {
    let emitters = emitters().get_untracked();
    let known = session.get_untracked();
    let previous = current_question(&known, order);
    if let Some(finding) = known.focus
        && let Some(heat) = emitters.findings.get(finding)
    {
        heat.cool();
    }
    session.update(|session| {
        session.answered.retain(|answered| *answered != index);
        session.skipped.retain(|skipped| *skipped != index);
        session.showing_finding = false;
        session.focus = None;
    });
    if let Some(previous) = previous
        && previous != index
    {
        question_heat(&emitters, order, previous).cool();
    }
    question_heat(&emitters, order, index).ignite_hold();
    glow::focus_finding(None);
    focus_request().set(Some(Focus::Answer(index)));
}

pub(crate) fn answer_question(
    state: &AppState,
    session: Signal<Session>,
    order: &[usize],
    index: usize,
) {
    if answer_of(state, index).trim().is_empty() {
        // An empty answer serializes as `Unanswered`; treat it as a skip so the
        // row does not claim the question was answered.
        skip_question(state, session, order, index);
        return;
    }
    session.update(|session| {
        if !session.answered.contains(&index) {
            session.answered.push(index);
        }
        session.showing_finding = false;
    });
    advance_question(session, order, index);
}

pub(crate) fn skip_question(
    state: &AppState,
    session: Signal<Session>,
    order: &[usize],
    index: usize,
) {
    // `start_revision` sends whatever the answer signal holds; clear it on skip.
    if let Some(question) = state.revision_questions.get_untracked().get(index) {
        question.answer.set(String::new());
    }
    session.update(|session| {
        if !session.skipped.contains(&index) {
            session.skipped.push(index);
        }
        session.showing_finding = false;
    });
    advance_question(session, order, index);
}

fn answer_of(state: &AppState, index: usize) -> String {
    state
        .revision_questions
        .get_untracked()
        .get(index)
        .map(|question| question.answer.get_untracked())
        .unwrap_or_default()
}

fn advance_question(session: Signal<Session>, order: &[usize], index: usize) {
    let emitters = emitters().get_untracked();
    question_heat(&emitters, order, index).cool();
    let next = current_question(&session.get_untracked(), order);
    if let Some(next) = next {
        question_heat(&emitters, order, next).ignite_hold();
    }
    focus_request().set(Some(match next {
        Some(index) => Focus::Answer(index),
        None => Focus::Prepare,
    }));
}
