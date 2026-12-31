//! Review questions: priority-ordered active question with answer input, cooled
//! question rows, and question answer/skip/reopen transitions.

use mt_core::{review::ClarificationPriority, settings::Language};
use nsh_base::input;
use nsh_core::{Color, prelude::*};

use crate::{
    state::{AppState, ReviewQuestionView, ReviewView},
    ui::{
        glow,
        motion::Heat,
        prims,
        review::{
            Emitters, Focus, S, Session, emitters, focus_request, focus_soon, heat_line,
            priority_label, s, ui_line, voice,
        },
        tokens::{
            self, FOCUS_RING, FOCUS_RING_OFFSET, SPACE_2, SPACE_3, SPACE_4, TYPE_UI, TYPE_UI_LINE,
            with_alpha,
        },
    },
};

/// Question ordinals in display order: priority first (Critical down), then the
/// model's own order.
pub(super) fn priority_order(questions: &[ReviewQuestionView]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..questions.len()).collect();
    order.sort_by_key(|index| (questions[*index].priority, *index));
    order
}

/// First question in display order that is neither answered nor skipped.
pub(super) fn current_question(session: &Session, order: &[usize]) -> Option<usize> {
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

/// The current HOT question with its `Why it matters:` and answer field, plus
/// the remaining questions as cooled single-line rows.
pub(super) fn questions(
    state: AppState,
    language: Language,
    session: Signal<Session>,
    review: &ReviewView,
    order: &[usize],
    emitters: &Emitters,
    stale: bool,
) -> Option<AnyElement> {
    if review.questions_detail.is_empty() {
        return None;
    }
    let session_now = session.get();
    let current = current_question(&session_now, order);
    let mut block = view()
        .test_id("review-questions")
        .w_full()
        .flex_col()
        .gap(px(SPACE_3));
    if let Some(index) = current
        && let Some(question) = review.questions_detail.get(index).cloned()
    {
        let heat = question_heat(emitters, order, index);
        block = block.child(current_question_block(
            state, language, session, order, question, index, &heat, stale,
        ));
    }
    let others: Vec<usize> = order
        .iter()
        .copied()
        .filter(|index| Some(*index) != current)
        .collect();
    if !others.is_empty() {
        block = block.child(
            view()
                .flex_col()
                .gap(px(SPACE_2))
                .children(others.into_iter().map(|index| {
                    let question = review.questions_detail.get(index);
                    let heat = question_heat(emitters, order, index);
                    let answered = session_now.answered.contains(&index);
                    let skipped = session_now.skipped.contains(&index);
                    let text = question
                        .map(|question| question.question.clone())
                        .unwrap_or_default();
                    let priority = question
                        .map(|question| priority_label(question.priority, language))
                        .unwrap_or_default();
                    let row = view()
                        .test_id("review-question-line")
                        .w_full()
                        .child(cooled_row(
                            &text, priority, &heat, language, stale, answered, skipped,
                        ));
                    if stale {
                        return row.into_element();
                    }
                    let reopen = {
                        let order = order.to_vec();
                        move || reopen_question(session, &order, index)
                    };
                    // A pressable wrapper would add an unnamed UIA button.
                    prims::press_feedback(
                        row.role(AccessibilityRole::Button)
                            .optional_label(Some(SharedString::from(text)))
                            .cursor_pointer()
                            .focus_visible(|style| style.text_color(|| tokens::palette().ink))
                            .on_press(reopen),
                    )
                    .into_element()
                })),
        );
    }
    Some(block.into_element())
}

#[allow(clippy::too_many_arguments)]
fn current_question_block(
    state: AppState,
    language: Language,
    session: Signal<Session>,
    order: &[usize],
    question: ReviewQuestionView,
    index: usize,
    heat: &Heat,
    stale: bool,
) -> impl IntoElement + use<> {
    let answer = state
        .revision_questions
        .get()
        .get(index)
        .map(|question| question.answer);
    let submit = {
        let state = state.clone();
        let order = order.to_vec();
        move || answer_question(state.clone(), session, &order, index)
    };
    let skip = {
        let state = state.clone();
        let order = order.to_vec();
        move || skip_question(state.clone(), session, &order, index)
    };
    let question_text = question.question.clone();
    let impact = question.impact.clone();
    let mut block = view()
        .test_id("review-question")
        .w_full()
        .flex_col()
        .gap(px(SPACE_2))
        .child(priority_heading(question.priority, heat, language, stale))
        .child(voice(question_text, heat, language, stale));
    if let Some(impact) = impact {
        block = block.child(
            view()
                .flex_col()
                .child(prims::rest(s(S::WhyItMatters, language)))
                .child(heat_line(impact, heat, language, stale, false)),
        );
    }
    if let Some(answer) = answer
        && !stale
    {
        block = block
            .child(answer_field(
                language,
                SharedString::from(question.question),
                answer,
                index,
                state.source_editor_focused,
                submit.clone(),
            ))
            .child(
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_4))
                    .pt(px(SPACE_2))
                    .child(prims::primary_action(
                        "review-answer-submit",
                        s(S::Answer, language),
                        submit,
                    ))
                    .child(prims::quiet_action(
                        "review-skip",
                        s(S::Skip, language),
                        skip,
                    )),
            );
    }
    block
}

fn priority_heading(
    priority: ClarificationPriority,
    heat: &Heat,
    language: Language,
    stale: bool,
) -> impl IntoElement + use<> {
    text(priority_label(priority, language))
        // Each Grotesk weight is registered under its own legacy family on Windows.
        .font_family(tokens::FONT_MEDIUM)
        .text_size(px(TYPE_UI))
        .line_height(move || px(ui_line(language)))
        .font_weight(tokens::WEIGHT_MEDIUM)
        .text_color(move || tokens::palette().ink)
        .bind_color(&heat.glyph(
            // Stale uses afterimage as the cold level so the label drains with the text.
            if stale {
                tokens::adaptive_color(|palette| palette.afterimage_ink)
            } else {
                tokens::adaptive_color(|palette| palette.ember)
            },
            tokens::adaptive_color(|palette| palette.ember),
            tokens::adaptive_color(|palette| palette.hot),
        ))
}

fn cooled_row(
    text: &str,
    priority: &str,
    heat: &Heat,
    language: Language,
    stale: bool,
    answered: bool,
    skipped: bool,
) -> impl IntoElement + use<> {
    let mut row = view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_3))
        .child(heat_line(priority.to_owned(), heat, language, stale, false))
        .child(heat_line(text.to_owned(), heat, language, stale, true));
    if answered {
        row = row.child(prims::rest(s(S::Answered, language)));
    }
    if skipped {
        row = row.child(prims::faint(s(S::Skipped, language)));
    }
    row
}

fn reopen_question(session: Signal<Session>, order: &[usize], index: usize) {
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

fn answer_question(state: AppState, session: Signal<Session>, order: &[usize], index: usize) {
    if answer_of(&state, index).trim().is_empty() {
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

fn skip_question(state: AppState, session: Signal<Session>, order: &[usize], index: usize) {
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

fn answer_field(
    language: Language,
    label: SharedString,
    answer: Signal<String>,
    index: usize,
    editor_focused: Signal<bool>,
    submit: impl Fn() + 'static,
) -> impl ParentElement {
    // Focus only on state entry, never on rebuild (which would steal focus from
    // `J`/`K` stepping) and never while the user types in the source editor.
    let reference = element_ref();
    let focus_reference = reference;
    effect(move || {
        if focus_request().get() == Some(Focus::Answer(index)) {
            focus_request().set(None);
            if editor_focused.get_untracked() {
                return;
            }
            focus_soon(focus_reference);
        }
    });
    view()
        .test_id("review-answer")
        .w_full()
        .p(px(FOCUS_RING_OFFSET))
        .border(px(FOCUS_RING))
        .border_color(Color::TRANSPARENT)
        .focus_within(|style| style.border_color(|| tokens::palette().ink))
        .child(
            input()
                .test_id("review-answer-input")
                .label(label)
                .element_ref(&reference)
                .value(answer)
                .auto_correct(false)
                .on_change(move |text: &str| answer.set(text.to_owned()))
                .on_submit(move |_: &str| submit())
                .placeholder(s(S::TypeYourAnswer, language))
                .font_family(tokens::FONT_INPUT)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .h(px(40.0))
                .px(px(SPACE_3))
                .bg(move || tokens::palette().room)
                .border(px(tokens::HAIRLINE))
                .border_color(move || with_alpha(tokens::palette().ink, 0.16))
                .focus_visible(|style| style.border_color(|| tokens::palette().ink)),
        )
}
