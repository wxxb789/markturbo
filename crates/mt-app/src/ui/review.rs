//! Owner lane: review.
//!
//! The field during review: the lens line, `Understood: <goal>`, the questions
//! (the current one HOT with its `Why it matters:` and its answer field), the
//! cooled question list, `All fields`, loading, stale and the diagnostics.
//!
//! The shell chooses this field surface and gives it its box; review owns its
//! reading position and contents. `review_session` owns UI session state and
//! emitter heat handles across rebuilds; `glow` draws the matching column
//! highlights.

use mt_core::{review::ArtifactLens, settings::Language};
use nsh_core::{EllipsizeMode, element::AdaptiveColor, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, RequestKind, ReviewView, Tab},
    ui::{
        glow,
        motion::Heat,
        prims,
        tokens::{
            self, SPACE_1, SPACE_2, SPACE_3, SPACE_4, SPACE_5, SPACE_XL, TYPE_MODEL,
            TYPE_MODEL_LINE, TYPE_UI, TYPE_UI_LINE, WEIGHT_MODEL,
        },
    },
};

mod questions;
#[path = "review_copy.rs"]
mod review_copy;
#[path = "review_session.rs"]
mod review_session;
mod states;

use questions::{current_question, priority_order, questions};
use review_copy::*;
pub(crate) use review_session::*;
use states::{cancelled, empty, failure_block, footer, loading_line, unavailable};

/// The review field.
pub fn field(state: AppState, language: Language) -> impl IntoElement {
    let session = session();
    observe(&state, session);
    loading_hint(&state, session);
    keys(&state, session);
    let lens_state = state.clone();
    let body_state = state;
    view()
        .test_id("review-field")
        .w_full()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .pt(px(SPACE_5))
        .child(
            view()
                .test_id("review-lens")
                .flex_shrink_0()
                .child(lens_line(lens_state, language)),
        )
        .child(body(body_state, language, session))
}

/// Window height less the title row, used to cap `All fields` scroll height
/// because the field's container sizes to its content.
fn field_height() -> f32 {
    let title = tokens::TITLE_ROW_H.max(prims::caption_insets().top.0);
    (window().height.0 - title).max(320.0)
}

fn body(state: AppState, language: Language, session: Signal<Session>) -> impl IntoElement {
    view()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .child(dynamic(move || {
            if let Some(view) = state.review_view.get() {
                return result(state.clone(), language, session, view).into_element();
            }
            if state.review_busy() {
                return loading_line(state.clone(), language).into_element();
            }
            if state.pending_consent_kind() == Some(RequestKind::Review) {
                return view()
                    .pt(px(SPACE_XL))
                    .child(prims::rest(i18n::t(language, Key::ReviewWaiting)))
                    .into_element();
            }
            if let Some(reason) = state.review_unavailable.get() {
                return unavailable(state.clone(), language, reason).into_element();
            }
            if session.get().cancelled {
                return cancelled(state.clone(), language).into_element();
            }
            empty(language).into_element()
        }))
}

fn result(
    state: AppState,
    language: Language,
    session: Signal<Session>,
    review: ReviewView,
) -> AnyElement {
    let content_empty = review.sections.is_empty()
        && review.findings_anchored.is_empty()
        && review.questions_detail.is_empty();
    if content_empty {
        if review.failure.is_some() || !review.status.is_empty() {
            return failure_block(state, language, &review).into_element();
        }
        return empty(language).into_element();
    }
    let emitters = emitters().get();
    let order = priority_order(&review.questions_detail);
    let stale = review.stale;
    let mut column = view()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .gap(px(SPACE_XL));
    if stale {
        column = column.child(stale_banner(state.clone(), language));
    }
    if review.partial {
        column = column.child(partial_banner(language));
    }
    column = column.child(intent(language, session, &review, &emitters, stale));
    if let Some(docked) = docked(state.clone(), language, session, &review, &emitters, stale) {
        column = column.child(docked);
    }
    if let Some(questions) = questions(
        state.clone(),
        language,
        session,
        &review,
        &order,
        &emitters,
        stale,
    ) {
        column = column.child(questions);
    }
    column
        .child(footer(state, language, session, &review))
        .into_element()
}

fn stale_banner(state: AppState, language: Language) -> impl IntoElement {
    let again = state.clone();
    let reference = element_ref();
    let focus_reference = reference;
    effect(move || {
        if focus_request().get() == Some(Focus::ReviewAgain) {
            focus_request().set(None);
            focus_soon(focus_reference);
        }
    });
    view()
        .test_id("review-stale")
        .w_full()
        .flex_col()
        .gap(px(SPACE_2))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .child(prims::ink(s(S::Stale, language)))
                .child(
                    prims::primary_action("review-again", s(S::ReviewAgain, language), move || {
                        again.start_review()
                    })
                    .element_ref(&reference),
                ),
        )
}

fn partial_banner(language: Language) -> impl IntoElement {
    view()
        .test_id("review-partial")
        .w_full()
        .flex_col()
        .gap(px(SPACE_1))
        .child(prims::ink(i18n::t(language, Key::ReviewPartial)))
        .child(prims::faint(s(S::PartialHint, language)))
}

fn lens_line(state: AppState, language: Language) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_1))
        .child(prims::rest(format!("{}:", s(S::Lens, language))))
        .child(prims::ink(move || {
            let lens = state
                .review_view
                .get_untracked()
                .and_then(|view| reviewed_tab(&state, &view))
                .map(|tab| ArtifactLens::infer_from_path(&tab.path))
                .unwrap_or_else(ArtifactLens::default_lens);
            SharedString::from(lens_label(lens, language))
        }))
}

/// The tab a review belongs to, read untracked so renders do not rebuild on
/// keystrokes in other documents.
fn reviewed_tab(state: &AppState, review: &ReviewView) -> Option<Tab> {
    let id = review.tab_id?;
    state
        .tabs
        .get_untracked()
        .iter()
        .find(|tab| tab.id == id)
        .cloned()
}

fn intent(
    language: Language,
    session: Signal<Session>,
    review: &ReviewView,
    emitters: &Emitters,
    stale: bool,
) -> impl IntoElement {
    let goal = review
        .sections
        .first()
        .and_then(|section| section.items.first())
        .cloned()
        .unwrap_or_default();
    let sections: Vec<(String, Vec<String>)> = review
        .sections
        .iter()
        .skip(1)
        .map(|section| (section.title.clone(), section.items.clone()))
        .collect();
    let toggle = session;
    let mut block = view()
        .test_id("review-intent")
        .w_full()
        .flex_col()
        .gap(px(SPACE_2))
        .pt(px(if stale || review.partial {
            0.0
        } else {
            SPACE_4
        }))
        .child(prims::rest(s(S::Understood, language)))
        .child(voice(goal, &emitters.goal, language, stale));
    if !sections.is_empty() {
        let mut disclosure =
            view()
                .flex_col()
                .items_start()
                .gap(px(SPACE_2))
                .child(prims::quiet_action(
                    "review-all-fields",
                    s(S::AllFields, language),
                    move || {
                        toggle.update(|session| session.all_fields = !session.all_fields);
                    },
                ));
        if session.get().all_fields {
            disclosure = disclosure.child(
                // Cap scroll height so the active question and footer remain visible.
                scroll()
                    .test_id("review-fields")
                    .w_full()
                    .max_h(move || px(sections_max_h()))
                    .child(
                        view()
                            .w_full()
                            .flex_col()
                            .gap(px(SPACE_3))
                            .pt(px(SPACE_2))
                            .children(sections.into_iter().map(|(title, items)| {
                                view()
                                    .test_id("review-section")
                                    .flex_col()
                                    .gap(px(SPACE_1))
                                    .child(prims::rest(title))
                                    .children(items.into_iter().map(prims::ink))
                                    .into_element()
                            })),
                    ),
            );
        }
        block = block.child(disclosure);
    }
    block
}

fn sections_max_h() -> f32 {
    (field_height() * 0.25).clamp(120.0, 260.0)
}

fn docked(
    state: AppState,
    language: Language,
    session: Signal<Session>,
    review: &ReviewView,
    emitters: &Emitters,
    stale: bool,
) -> Option<AnyElement> {
    let selected = session.get();
    let (index, finding) = selected.focus.and_then(|index| {
        review
            .findings_anchored
            .get(index)
            .map(|finding| (index, finding.clone()))
    })?;
    if !selected.showing_finding {
        return None;
    }
    let heat = emitters
        .findings
        .get(index)
        .cloned()
        .unwrap_or_else(Heat::default);
    let lines = reviewed_tab(&state, review)
        .map(|tab| tab.text.get_untracked())
        .as_ref()
        .and_then(|text| glow::finding_lines(&finding, text))
        .map(|(first, last)| lines_label(first, last));
    let mut block = view().test_id("review-docked").w_full().flex_col().child(
        view()
            .test_id("review-finding")
            .w_full()
            .flex_col()
            .gap(px(SPACE_2))
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .child(
                        view()
                            .test_id("review-finding-kind")
                            .child(prims::rest(finding_kind(&finding, language))),
                    )
                    .child(
                        view()
                            .child(prims::faint(match lines {
                                Some(lines) => format!(" · {lines}"),
                                None => String::new(),
                            }))
                            .into_element(),
                    ),
            )
            .child(voice(finding.text, &heat, language, stale)),
    );
    // Bloom tracks heat so stale drain fades it with the words.
    block = block.child(prims::bloom(heat, 6.0));
    Some(block.into_element())
}

fn heat_colors(stale: bool) -> (AdaptiveColor, AdaptiveColor, AdaptiveColor) {
    let cold = if stale {
        tokens::adaptive_color(|palette| palette.afterimage_ink)
    } else {
        tokens::adaptive_color(|palette| palette.ink)
    };
    (
        cold,
        tokens::adaptive_color(|palette| palette.ember),
        tokens::adaptive_color(|palette| palette.hot),
    )
}

/// Model voice (22/30, 1.75 line height for Chinese). When `stale`, the
/// afterimage becomes the cold level so words drain with the column afterimage.
fn voice<T: IntoReactive<SharedString>>(
    content: T,
    heat: &Heat,
    language: Language,
    stale: bool,
) -> impl IntoElement + use<T> {
    #[cfg(test)]
    let optics = global::<Option<tokens::CjkOptics>>()
        .get_untracked()
        .unwrap_or(tokens::CJK_OPTICS);
    #[cfg(not(test))]
    let optics = tokens::CJK_OPTICS;
    let (ink, ember, hot) = heat_colors(stale);
    prims::script_text(content, TYPE_MODEL, WEIGHT_MODEL, optics)
        .font_family(tokens::FONT_MODEL)
        .font_weight(WEIGHT_MODEL)
        .text_size(px(TYPE_MODEL))
        .line_height(move || px(model_line(language)))
        .text_color(move || tokens::palette().ink)
        .bind_color(&heat.glyph(ink, ember, hot))
}

/// UI-size line following a heat. `one_line` ellipsizes cooled question words
/// so the state marker keeps its room.
fn heat_line<T: IntoReactive<SharedString>>(
    content: T,
    heat: &Heat,
    language: Language,
    stale: bool,
    one_line: bool,
) -> impl IntoElement + use<T> {
    let (ink, ember, hot) = heat_colors(stale);
    let line = text(content)
        .font_family(tokens::FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(move || px(ui_line(language)))
        .text_color(move || tokens::palette().ink)
        .bind_color(&heat.glyph(ink, ember, hot));
    if one_line {
        line.flex_1()
            .min_w(px(0.0))
            .number_of_lines(1u32)
            .text_overflow(EllipsizeMode::Tail)
    } else {
        line
    }
}

fn ui_line(language: Language) -> f32 {
    if language == Language::Chinese {
        TYPE_UI * tokens::CJK_LINE_FACTOR
    } else {
        TYPE_UI_LINE
    }
}

fn model_line(language: Language) -> f32 {
    if language == Language::Chinese {
        TYPE_MODEL * tokens::CJK_LINE_FACTOR
    } else {
        TYPE_MODEL_LINE
    }
}

#[cfg(test)]
mod tests;
