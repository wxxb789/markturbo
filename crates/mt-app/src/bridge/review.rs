use mt_core::settings::Language;
use nsh_core::prelude::*;

use super::view_model;
use crate::{
    i18n::{self, Key},
    state::{AppState, RequestKind, ReviewFailure, ReviewUnavailable, ReviewView, flow_copy},
    ui::{
        glow,
        review::{self, Focus, review_copy::*},
    },
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Review>();
    review::heat::register(registry);
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReviewSectionRow {
    pub title: String,
    pub items: Vec<String>,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReviewDocked {
    pub emitter: String,
    pub kind: String,
    pub lines: String,
    pub text: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReviewCurrentQuestion {
    pub index: u32,
    pub emitter: String,
    pub priority: String,
    pub question: String,
    pub impact: Option<String>,
    pub answerable: bool,
    pub answer: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReviewQuestionRow {
    pub index: u32,
    pub emitter: String,
    pub priority: String,
    pub question: String,
    pub answered: bool,
    pub skipped: bool,
}

#[derive(Clone, PartialEq, Default, JsObject)]
pub struct ReviewModel {
    /// `result`, `failure`, `loading`, `waiting`, `unavailable`, `cancelled`
    /// or `empty`.
    pub phase: String,
    pub lens: String,
    pub stale: bool,
    pub partial: bool,
    pub goal: String,
    pub sections: Vec<ReviewSectionRow>,
    pub all_fields: bool,
    pub docked: Option<ReviewDocked>,
    pub has_questions: bool,
    pub current: Option<ReviewCurrentQuestion>,
    pub others: Vec<ReviewQuestionRow>,
    pub findings: u32,
    pub findings_count: String,
    pub done: bool,
    pub revision_waiting: bool,
    pub reviewing_with: String,
    pub slow: bool,
    pub headline: String,
    pub headline_danger: bool,
    pub detail: Option<String>,
    pub action: String,
    pub not_set_up: bool,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReviewFocus {
    /// `answer:<ordinal>`, `prepare`, `again` or empty.
    pub token: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReviewStrings {
    pub lens: String,
    pub understood: String,
    pub all_fields: String,
    pub why_it_matters: String,
    pub answer: String,
    pub skip: String,
    pub answered: String,
    pub skipped: String,
    pub prepare_revision: String,
    pub review_again: String,
    pub close: String,
    pub cancel: String,
    pub usually_seconds: String,
    pub cancelled: String,
    pub stale: String,
    pub try_again: String,
    pub stated_in_the_text: String,
    pub inferred: String,
    pub words: String,
    pub type_your_answer: String,
    pub step_through: String,
    pub next_finding: String,
    pub previous_finding: String,
    pub partial: String,
    pub partial_hint: String,
    pub empty: String,
    pub waiting: String,
    pub revision_waiting: String,
}

#[module]
pub struct Review;

#[module]
impl Review {
    pub fn model(_cx: &mut ModuleCx) -> Memo<ReviewModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }

    pub fn strings(_cx: &mut ModuleCx) -> Memo<ReviewStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    /// The control that should take the keyboard once.
    pub fn focus(_cx: &mut ModuleCx) -> Memo<ReviewFocus> {
        view_model(|| ReviewFocus {
            token: token(review::focus_request().get()),
        })
    }

    /// Takes the pending focus request; whether the caller should focus.
    pub fn claim_focus(wanted: String, _cx: &mut ModuleCx) -> bool {
        let request = review::focus_request().get_untracked();
        if request.is_none() || token(request) != wanted {
            return false;
        }
        review::focus_request().set(None);
        // An answer never takes the keyboard from the source editor.
        !matches!(request, Some(Focus::Answer(_)))
            || !crate::host::state().source_editor_focused.get_untracked()
    }

    pub fn toggle_all_fields(_cx: &mut ModuleCx) {
        review::session().update(|session| session.all_fields = !session.all_fields);
    }

    pub fn set_answer(index: u32, text: String, _cx: &mut ModuleCx) {
        if let Some(question) = crate::host::state()
            .revision_questions
            .get_untracked()
            .get(index as usize)
        {
            question.answer.set(text);
        }
    }

    pub fn answer(index: u32, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(order) = order(&state) {
            review::answer_question(&state, review::session(), &order, index as usize);
        }
    }

    pub fn skip(index: u32, _cx: &mut ModuleCx) {
        let state = crate::host::state();
        if let Some(order) = order(&state) {
            review::skip_question(&state, review::session(), &order, index as usize);
        }
    }

    pub fn reopen(index: u32, _cx: &mut ModuleCx) {
        if let Some(order) = order(&crate::host::state()) {
            review::reopen_question(review::session(), &order, index as usize);
        }
    }

    pub fn step(delta: i32, _cx: &mut ModuleCx) {
        review::step_finding(&crate::host::state(), review::session(), delta);
    }

    pub fn prepare(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        let Some(order) = order(&state) else {
            return;
        };
        let session = review::session();
        if review::current_question(&session.get_untracked(), &order).is_none() {
            session.update(|session| session.showing_finding_before_revision = None);
            state.start_revision();
        } else {
            review::prepare_revision(&state, session);
        }
    }

    pub fn review_again(_cx: &mut ModuleCx) {
        crate::host::state().start_review();
    }

    pub fn cancel_wait(_cx: &mut ModuleCx) {
        review::mark_wait_cancelled();
        crate::host::state().cancel_review_in_flight();
    }

    pub fn open_settings(_cx: &mut ModuleCx) {
        crate::host::state().open_settings();
    }

    pub fn close(_cx: &mut ModuleCx) {
        let state = crate::host::state();
        state.close_review();
        state.focus_editor();
    }
}

fn token(focus: Option<Focus>) -> String {
    match focus {
        Some(Focus::Answer(index)) => format!("answer:{index}"),
        Some(Focus::Prepare) => "prepare".to_owned(),
        Some(Focus::ReviewAgain) => "again".to_owned(),
        None => String::new(),
    }
}

fn order(state: &AppState) -> Option<Vec<usize>> {
    state
        .review_view
        .get_untracked()
        .map(|view| review::priority_order(&view.questions_detail))
}

fn model(state: &AppState) -> ReviewModel {
    let language = state.settings.get().language;
    let session = review::session();
    let model = ReviewModel {
        lens: lens_label(review::mounted_lens().get().0, language).to_owned(),
        ..ReviewModel::default()
    };
    let phase = |phase: &str, model: ReviewModel| ReviewModel {
        phase: phase.to_owned(),
        ..model
    };
    if let Some(view) = state.review_view.get() {
        return result(state, language, view, model);
    }
    if state.review_busy() {
        return phase(
            "loading",
            ReviewModel {
                reviewing_with: reviewing_with(state, language).to_string(),
                slow: session.get().slow,
                ..model
            },
        );
    }
    if state.pending_consent_kind() == Some(RequestKind::Review) {
        return phase("waiting", model);
    }
    if let Some(reason) = state.review_unavailable.get() {
        let (headline, hint, action) = match reason {
            ReviewUnavailable::NotSetUp => (S::NoModelSetUp, S::NoModelHint, S::OpenSettings),
            ReviewUnavailable::Unpreparable => {
                (S::CouldNotPrepare, S::CouldNotPrepareHint, S::TryAgain)
            }
        };
        return phase(
            "unavailable",
            ReviewModel {
                headline: s(headline, language).to_owned(),
                detail: Some(s(hint, language).to_owned()),
                action: s(action, language).to_owned(),
                not_set_up: reason == ReviewUnavailable::NotSetUp,
                ..model
            },
        );
    }
    let cancelled = session.get().cancelled;
    phase(if cancelled { "cancelled" } else { "empty" }, model)
}

fn result(
    state: &AppState,
    language: Language,
    view: ReviewView,
    mut model: ReviewModel,
) -> ReviewModel {
    if view.sections.is_empty()
        && view.findings_anchored.is_empty()
        && view.questions_detail.is_empty()
    {
        if view.failure.is_none() && view.status.is_empty() {
            model.phase = "empty".to_owned();
            return model;
        }
        model.phase = "failure".to_owned();
        let (headline, detail, action) = match view.failure {
            Some(ReviewFailure::Timeout) => (timed_out(language), None, S::TryAgain),
            Some(ReviewFailure::Malformed) => {
                (s(S::CouldNotRead, language).to_owned(), None, S::TryAgain)
            }
            Some(ReviewFailure::Cancelled) => {
                (s(S::Cancelled, language).to_owned(), None, S::ReviewAgain)
            }
            _ => (view.status, view.diagnostic, S::TryAgain),
        };
        model.headline = headline;
        model.headline_danger = matches!(
            view.failure,
            Some(ReviewFailure::Timeout | ReviewFailure::Malformed | ReviewFailure::Other)
        );
        model.detail = detail;
        model.action = s(action, language).to_owned();
        return model;
    }
    let session = review::session().get();
    let order = review::priority_order(&view.questions_detail);
    let current = review::current_question(&session, &order);
    let slot = |index: usize| {
        let slot = order.iter().position(|slot| *slot == index);
        format!("question:{}", slot.unwrap_or(index))
    };
    model.phase = "result".to_owned();
    model.stale = view.stale;
    model.partial = view.partial;
    model.goal = view
        .sections
        .first()
        .and_then(|section| section.items.first())
        .cloned()
        .unwrap_or_default();
    model.sections = view
        .sections
        .iter()
        .skip(1)
        .map(|section| ReviewSectionRow {
            title: section.title.clone(),
            items: section.items.clone(),
        })
        .collect();
    model.all_fields = session.all_fields;
    model.docked = session
        .focus
        .filter(|_| session.showing_finding)
        .and_then(|index| {
            let finding = view.findings_anchored.get(index)?;
            let lines = review::reviewed_tab(state, &view)
                .map(|tab| tab.text.get_untracked())
                .as_ref()
                .and_then(|text| glow::finding_lines(finding, text))
                .map(|(first, last)| format!(" · {}", lines_label(first, last)))
                .unwrap_or_default();
            Some(ReviewDocked {
                emitter: format!("finding:{index}"),
                kind: finding_kind(finding, language).to_owned(),
                lines,
                text: finding.text.clone(),
            })
        });
    model.has_questions = !view.questions_detail.is_empty();
    model.current = current.and_then(|index| {
        let question = view.questions_detail.get(index)?;
        let answer = state
            .revision_questions
            .get()
            .get(index)
            .map(|question| question.answer.get());
        Some(ReviewCurrentQuestion {
            index: index as u32,
            emitter: slot(index),
            priority: priority_label(question.priority, language).to_owned(),
            question: question.question.clone(),
            impact: question.impact.clone(),
            answerable: answer.is_some() && !view.stale,
            answer: answer.unwrap_or_default(),
        })
    });
    model.others = order
        .iter()
        .copied()
        .filter(|index| Some(*index) != current)
        .map(|index| {
            let question = view.questions_detail.get(index);
            ReviewQuestionRow {
                index: index as u32,
                emitter: slot(index),
                priority: question
                    .map(|question| priority_label(question.priority, language).to_owned())
                    .unwrap_or_default(),
                question: question
                    .map(|question| question.question.clone())
                    .unwrap_or_default(),
                answered: session.answered.contains(&index),
                skipped: session.skipped.contains(&index),
            }
        })
        .collect();
    model.findings = view.findings_anchored.len() as u32;
    model.findings_count = step_hint(view.findings_anchored.len(), language);
    model.done = view.questions_detail.is_empty() || current.is_none();
    model.revision_waiting = state.revision_busy_elsewhere();
    model
}

fn strings(language: Language) -> ReviewStrings {
    let own = |key| s(key, language).to_owned();
    let shared = |key| i18n::t(language, key).to_owned();
    ReviewStrings {
        lens: format!("{}:", s(S::Lens, language)),
        understood: own(S::Understood),
        all_fields: own(S::AllFields),
        why_it_matters: own(S::WhyItMatters),
        answer: own(S::Answer),
        skip: own(S::Skip),
        answered: own(S::Answered),
        skipped: own(S::Skipped),
        prepare_revision: own(S::PrepareRevision),
        review_again: own(S::ReviewAgain),
        close: own(S::Close),
        cancel: own(S::Cancel),
        usually_seconds: own(S::UsuallySeconds),
        cancelled: own(S::Cancelled),
        stale: own(S::Stale),
        try_again: own(S::TryAgain),
        stated_in_the_text: own(S::StatedInTheText),
        inferred: own(S::InferredLegend),
        words: own(S::WordsSwatch),
        type_your_answer: own(S::TypeYourAnswer),
        step_through: own(S::StepThrough),
        next_finding: own(S::StepFindings),
        previous_finding: own(S::StepFindingsBack),
        partial: shared(Key::ReviewPartial),
        partial_hint: own(S::PartialHint),
        empty: own(S::Empty),
        waiting: shared(Key::ReviewWaiting),
        revision_waiting: flow_copy::S::RevisionWaitingElsewhere
            .text(language)
            .to_owned(),
    }
}
