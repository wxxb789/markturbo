//! Review footer and non-result states: legend, findings stepper, action row,
//! loading/cancelled/empty/unavailable/failure views.

use mt_core::settings::Language;
use nsh_core::{Color, prelude::*};

use crate::{
    state::{AppState, ReviewFailure, ReviewUnavailable, ReviewView, flow_copy},
    ui::{
        prims,
        review::{
            Focus, S, Session, current_question, focus_request, focus_soon, prepare_revision,
            priority_order, reviewing_with, s, session, step_finding, step_hint, timed_out,
        },
        tokens::{self, SPACE_2, SPACE_3, SPACE_4, SPACE_XL, TYPE_UI, TYPE_UI_LINE},
    },
};

pub(super) fn findings_stepper(
    state: &AppState,
    session: Signal<Session>,
    language: Language,
    findings: usize,
) -> AnyElement {
    let mut row = view()
        .test_id("review-findings-stepper")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(SPACE_2))
        .child(
            view()
                .test_id("review-findings-count")
                .child(tokens::mono_count(prims::rest(step_hint(
                    findings, language,
                )))),
        );
    if findings > 0 {
        row = row
            .child(step_control(
                "review-findings-step",
                S::StepFindings,
                "J",
                1,
                state,
                session,
                language,
            ))
            .child(prims::rest("/"))
            .child(step_control(
                "review-findings-back",
                S::StepFindingsBack,
                "K",
                -1,
                state,
                session,
                language,
            ))
            .child(prims::rest(s(S::StepThrough, language)));
    }
    row.into_element()
}

fn step_control(
    id: &'static str,
    label: S,
    key: &'static str,
    delta: i32,
    state: &AppState,
    session: Signal<Session>,
    language: Language,
) -> AnyElement {
    let state = state.clone();
    let step = move || step_finding(&state, session, delta);
    // A pressable wrapper would add an unnamed UIA button.
    prims::press_feedback(
        view()
            .test_id(id)
            .role(AccessibilityRole::Button)
            .optional_label(Some(SharedString::from(s(label, language))))
            .cursor_pointer()
            .focus_visible(|style| style.text_color(|| tokens::palette().ink))
            .on_press(step),
    )
    .child(prims::kbd(key))
    .into_element()
}

/// Legend and footer actions. A stale result omits `Prepare revision` so the
/// banner's `Review again` stays the only next action.
pub(super) fn footer(
    state: AppState,
    language: Language,
    session: Signal<Session>,
    review: &ReviewView,
) -> impl IntoElement {
    let session_now = session.get();
    let order = priority_order(&review.questions_detail);
    let done =
        review.questions_detail.is_empty() || current_question(&session_now, &order).is_none();
    let stale = review.stale;
    let waiting = state.revision_busy_elsewhere();
    let waiting_state = state.clone();
    let prepare_state = state.clone();
    let prepare_session = session;
    let close_state = state.clone();
    view()
        .test_id("review-footer")
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .pb(px(SPACE_2))
        .child(
            view()
                .test_id("review-legend")
                .w_full()
                .flex_col()
                .gap(px(SPACE_2))
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .flex_wrap()
                        .gap(px(SPACE_4))
                        .child(
                            view()
                                .test_id("review-legend-stated")
                                .flex_row()
                                .items_center()
                                .gap(px(SPACE_2))
                                .child(prims::emitter_plate(
                                    text(s(S::WordsSwatch, language))
                                        .font_family(tokens::FONT_SOURCE)
                                        .text_size(px(12.5))
                                        .line_height(px(16.0))
                                        .text_color(move || tokens::palette().ember)
                                        .bg_linear_to_b()
                                        .gradient_from(Color::TRANSPARENT)
                                        .gradient_via(move || tokens::palette().ember_bloom)
                                        .gradient_to(Color::TRANSPARENT),
                                ))
                                .child(prims::rest(s(S::StatedInTheText, language))),
                        )
                        .child(
                            view()
                                .test_id("review-legend-inferred")
                                .flex_row()
                                .items_center()
                                .gap(px(SPACE_2))
                                .child(haze_swatch())
                                .child(prims::rest(s(S::InferredLegend, language))),
                        ),
                )
                .child(findings_stepper(
                    &state,
                    session,
                    language,
                    review.findings_anchored.len(),
                )),
        )
        .child(
            view()
                .test_id("review-actions")
                .w_full()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(SPACE_2))
                .child(if stale {
                    view().into_element()
                } else if done {
                    let reference = element_ref();
                    let focus_reference = reference;
                    effect(move || {
                        if focus_request().get() == Some(Focus::Prepare) {
                            focus_request().set(None);
                            focus_soon(focus_reference);
                        }
                    });
                    prims::primary_action(
                        "review-prepare",
                        s(S::PrepareRevision, language),
                        move || {
                            prepare_session.update(|session| {
                                session.showing_finding_before_revision = None;
                            });
                            prepare_state.start_revision();
                        },
                    )
                    .disabled(move || waiting)
                    .disabled_style(|s| s.opacity(0.45))
                    .element_ref(&reference)
                    .into_element()
                } else {
                    prims::quiet_action(
                        "review-prepare",
                        s(S::PrepareRevision, language),
                        move || prepare_revision(&prepare_state, prepare_session),
                    )
                    .disabled(move || waiting)
                    .disabled_style(|s| s.opacity(0.45))
                    .into_element()
                })
                .child(when(
                    move || waiting_state.revision_busy_elsewhere() && !stale,
                    move || {
                        prims::faint(flow_copy::S::RevisionWaitingElsewhere.text(language))
                            .into_element()
                    },
                ))
                .child(prims::quiet_action(
                    "review-close",
                    s(S::Close, language),
                    move || {
                        close_state.close_review();
                        close_state.focus_editor();
                    },
                )),
        )
}

fn haze_swatch() -> impl IntoElement {
    view()
        .test_id("review-legend-inferred-swatch")
        .w(px(26.0))
        .h(px(16.0))
        .border_l(px(2.0))
        .border_l_color(move || tokens::palette().haze_edge)
        .bg_linear_to_r()
        .gradient_from(move || tokens::palette().haze)
        .gradient_to(Color::TRANSPARENT)
}

pub(super) fn failure_block(
    state: AppState,
    language: Language,
    review: &ReviewView,
) -> impl IntoElement {
    let again = state.clone();
    let (headline, detail, action) = match review.failure {
        Some(ReviewFailure::Timeout) => (timed_out(language), None, s(S::TryAgain, language)),
        Some(ReviewFailure::Malformed) => (
            s(S::CouldNotRead, language).to_owned(),
            None,
            s(S::TryAgain, language),
        ),
        Some(ReviewFailure::Cancelled) => (
            s(S::Cancelled, language).to_owned(),
            None,
            s(S::ReviewAgain, language),
        ),
        _ => (
            review.status.clone(),
            review.diagnostic.clone(),
            s(S::TryAgain, language),
        ),
    };
    let headline = match review.failure {
        Some(ReviewFailure::Timeout | ReviewFailure::Malformed | ReviewFailure::Other) => {
            text(headline)
                .font_family(tokens::FONT_UI)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .text_color(move || tokens::palette().danger)
                .into_element()
        }
        _ => prims::ink(headline).into_element(),
    };
    let mut block = view()
        .test_id("review-failure")
        .pt(px(SPACE_XL))
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .child(headline);
    if let Some(detail) = detail {
        block = block.child(prims::faint(detail));
    }
    block.child(prims::primary_action("review-again", action, move || {
        again.start_review()
    }))
}

pub(super) fn loading_line(state: AppState, language: Language) -> impl IntoElement {
    let cancel_state = state.clone();
    let host = reviewing_with(&state, language);
    view()
        .pt(px(SPACE_XL))
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .child(prims::rest(host))
                .child(prims::quiet_action(
                    "review-cancel",
                    s(S::Cancel, language),
                    move || {
                        session().update(|session| session.cancelled = true);
                        cancel_state.cancel_review_in_flight();
                    },
                )),
        )
        .child(when(
            move || session().get().slow,
            move || prims::faint(s(S::UsuallySeconds, language)).into_element(),
        ))
}

pub(super) fn cancelled(state: AppState, language: Language) -> impl IntoElement {
    let again = state.clone();
    view()
        .test_id("review-cancelled")
        .pt(px(SPACE_XL))
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .child(prims::rest(s(S::Cancelled, language)))
        .child(prims::quiet_action(
            "review-again",
            s(S::ReviewAgain, language),
            move || again.start_review(),
        ))
}

pub(super) fn empty(language: Language) -> impl IntoElement {
    view()
        .test_id("review-empty")
        .w_full()
        .pt(px(SPACE_XL))
        .child(
            view()
                .test_id("review-empty-copy")
                .child(prims::rest(s(S::Empty, language))),
        )
}

pub(super) fn unavailable(
    state: AppState,
    language: Language,
    reason: ReviewUnavailable,
) -> impl IntoElement {
    let action_state = state.clone();
    let retry_state = state.clone();
    let close = state.clone();
    let (headline, hint, label, opens_settings) = match reason {
        ReviewUnavailable::NotSetUp => (
            s(S::NoModelSetUp, language),
            s(S::NoModelHint, language),
            s(S::OpenSettings, language),
            true,
        ),
        ReviewUnavailable::Unpreparable => (
            s(S::CouldNotPrepare, language),
            s(S::CouldNotPrepareHint, language),
            s(S::TryAgain, language),
            false,
        ),
    };
    let mut actions = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(SPACE_4))
        .child(prims::primary_action(
            "review-open-settings",
            label,
            move || {
                if opens_settings {
                    action_state.open_settings();
                } else {
                    action_state.start_review();
                }
            },
        ));
    if reason == ReviewUnavailable::NotSetUp {
        actions = actions.child(prims::quiet_action(
            "review-again",
            s(S::TryAgain, language),
            move || retry_state.start_review(),
        ));
    }
    view()
        .test_id("review-unavailable")
        .pt(px(SPACE_XL))
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .child(prims::ink(headline))
        .child(prims::rest(hint))
        .child(actions.child(prims::quiet_action(
            "review-close",
            s(S::Close, language),
            move || {
                close.close_review();
                close.focus_editor();
            },
        )))
}
