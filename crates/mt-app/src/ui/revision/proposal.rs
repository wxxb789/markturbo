use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::{
    state::{AppState, RevisionDecisions, RevisionHunkView},
    ui::{
        motion::Heat,
        prims,
        tokens::{self, SPACE_2, SPACE_3},
    },
};

use super::{copy::S, decide};

/// Tallest the docked hunk text grows before scrolling inside the proposal so
/// `Accept` stays pinned and never hides lines.
const HUNK_VIEW_MAX_H: f32 = 360.0;
const DIGEST_CHARS: usize = 72;

/// Hunk rows inside a scroll view that centres them while they fit and reveals
/// the docked row when they overflow.
pub(super) fn rows(
    state: AppState,
    language: Language,
    hunks: Signal<Vec<RevisionHunkView>>,
    now: Signal<RevisionDecisions>,
    heat: Heat,
) -> impl IntoElement {
    let list_state = state.clone();
    let reference = element_ref();
    let viewport: Signal<f32> = signal(0.0);
    let watched = reference;
    watch_scroll(
        move || watched.node(),
        move |event: &ScrollEvent| {
            let height = event.size.height.0;
            if viewport.get_untracked() != height {
                viewport.set(height);
            }
        },
    );
    scroll()
        .test_id("revision-rows")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .element_ref(&reference)
        .child(
            view()
                .w_full()
                .min_h(move || px(viewport.get()))
                .flex_col()
                .justify_center()
                .child(view().w_full().flex_col().gap(px(SPACE_2)).child(each(
                    move || hunks.get(),
                    |hunk: &RevisionHunkView| hunk.ordinal,
                    move |hunk: ReadSignal<RevisionHunkView>, index: ReadSignal<usize>| {
                        let docked = move || {
                            hunks.with(|hunks| now.with(|now| now.docked(hunks)))
                                == Some(index.get())
                        };
                        let docked_state = list_state.clone();
                        let line_state = list_state.clone();
                        let row_heat = heat.clone();
                        // Row keys restart per proposal, so every field stays bound to `hunk`.
                        let row = view().w_full().child(
                            when(docked, move || {
                                docked_proposal(
                                    docked_state.clone(),
                                    language,
                                    hunk,
                                    &row_heat,
                                    now,
                                )
                            })
                            .otherwise(move || {
                                one_line(line_state.clone(), language, hunk, now, index)
                            }),
                        );
                        let row_ref = element_ref();
                        let reveal = move || {
                            hunks.with(|hunks| now.with(|now| now.docked(hunks)))
                                == Some(index.get())
                        };
                        effect(move || {
                            if reveal() {
                                // `J`/`K` stepping stays instant: unanimated reveal in the press frame.
                                row_ref.reveal(
                                    RevealOptions::default()
                                        .vertical(ScrollAlignment::Center)
                                        .animated(false),
                                );
                            }
                        });
                        row.element_ref(&row_ref)
                    },
                ))),
        )
}

fn docked_proposal(
    state: AppState,
    language: Language,
    hunk: ReadSignal<RevisionHunkView>,
    heat: &Heat,
    now: Signal<RevisionDecisions>,
) -> impl IntoElement + use<> {
    let reason = move || hunk.with(|hunk| hunk.rationale.clone());
    let message_condition = {
        let state = state.clone();
        move || hunk.with(|hunk| cannot_apply(&state, hunk))
    };
    let accept_condition = {
        let state = state.clone();
        move || hunk.with(|hunk| state.revision_is_stale() || cannot_apply(&state, hunk))
    };
    let decided_condition =
        move || hunk.with(|hunk| now.with(|now| now.decision(hunk.change_id).is_some()));
    let decision_word = move || match hunk.with(|hunk| now.with(|now| now.decision(hunk.change_id)))
    {
        Some(true) => S::Accepted.text(language),
        _ => S::Rejected.text(language),
    };
    let has_before = move || hunk.with(|hunk| !hunk.before.is_empty());
    let has_after = move || hunk.with(|hunk| !hunk.after.is_empty());
    let indexed_lines = |pick: fn(&RevisionHunkView) -> &str| {
        move || {
            hunk.with(|hunk| {
                hunk_lines(pick(hunk))
                    .into_iter()
                    .enumerate()
                    .collect::<Vec<(usize, SharedString)>>()
            })
        }
    };
    let before_lines = indexed_lines(|hunk| &hunk.before);
    let after_lines = indexed_lines(|hunk| &hunk.after);
    let accept_state = state.clone();
    let reject_state = state;

    view()
        .test_id("revision-proposal")
        .relative()
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .child(halo_off_the_pointer(heat))
        .child(
            scroll()
                .test_id("revision-proposal-text")
                .max_h(px(HUNK_VIEW_MAX_H))
                .w_full()
                .child(
                    view()
                        .w_full()
                        .flex_col()
                        .gap(px(SPACE_3))
                        .child(when(decided_condition, move || {
                            view()
                                .test_id("revision-proposal-decision")
                                .child(prims::rest(decision_word))
                        }))
                        .child(prims::rest(reason))
                        .child(when(has_before, move || {
                            view()
                                .test_id("revision-proposal-before")
                                .w_full()
                                .flex_col()
                                .child(each(
                                    before_lines,
                                    |(index, _): &(usize, SharedString)| *index,
                                    move |line: ReadSignal<(usize, SharedString)>, _| {
                                        text(move || line.with(|(_, line)| line.clone()))
                                            .font_family(tokens::FONT_SOURCE)
                                            .text_size(px(tokens::TYPE_SOURCE))
                                            .line_height(px(tokens::TYPE_SOURCE_LINE))
                                            .text_color(move || tokens::palette().removed)
                                            .line_through()
                                            .underline()
                                            .text_decoration_color(move || {
                                                tokens::palette().removed
                                            })
                                            .text_decoration_thickness(px(tokens::HAIRLINE))
                                    },
                                ))
                        }))
                        .child(when(has_after, {
                            let after_heat = heat.clone();
                            move || {
                                let lines_heat = after_heat.clone();
                                view()
                                    .test_id("revision-proposal-after")
                                    .label(S::Proposed.text(language))
                                    .w_full()
                                    .flex_col()
                                    .child(
                                        view()
                                            .w_full()
                                            .flex_col()
                                            .bg(move || tokens::palette().added_plate)
                                            .child(each(
                                                after_lines,
                                                |(index, _): &(usize, SharedString)| *index,
                                                move |line: ReadSignal<(usize, SharedString)>, _| {
                                                    let added = lines_heat.glyph(
                                                        tokens::adaptive_color(|palette| {
                                                            palette.ink
                                                        }),
                                                        tokens::adaptive_color(|palette| {
                                                            palette.ember
                                                        }),
                                                        tokens::adaptive_color(|palette| {
                                                            palette.added
                                                        }),
                                                    );
                                                    text(move || {
                                                        line.with(|(_, line)| line.clone())
                                                    })
                                                    .font_family(tokens::FONT_SOURCE)
                                                    .text_size(px(tokens::TYPE_SOURCE))
                                                    .line_height(px(tokens::TYPE_SOURCE_LINE))
                                                    .text_color(move || tokens::palette().added)
                                                    .bind_color(&added)
                                                },
                                            )),
                                    )
                                    .child(prims::bloom(after_heat.clone(), 6.0))
                            }
                        })),
                ),
        )
        .child(when(message_condition, move || {
            view()
                .test_id("revision-proposal-blocked")
                .child(prims::ink(S::CannotApply.text(language)))
        }))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(SPACE_3))
                .child(
                    prims::primary_action("revision-accept", S::Accept.text(language), {
                        let state = accept_state.clone();
                        let heat = heat.clone();
                        move || decide(&state, &heat, true)
                    })
                    .disabled(accept_condition)
                    .disabled_style(|style| style.opacity(0.5)),
                )
                .child(prims::quiet_action(
                    "revision-reject",
                    S::Reject.text(language),
                    {
                        let state = reject_state.clone();
                        let heat = heat.clone();
                        move || decide(&state, &heat, false)
                    },
                )),
        )
}

/// Halo plate kept off the pointer so rows above/below remain clickable where it bleeds.
fn halo_off_the_pointer(heat: &Heat) -> impl IntoElement + use<> {
    view()
        .absolute()
        .inset(px(0.0))
        .pointer_events(PointerEvents::None)
        .child(prims::halo(heat.clone()))
}

fn one_line(
    state: AppState,
    language: Language,
    hunk: ReadSignal<RevisionHunkView>,
    now: Signal<RevisionDecisions>,
    index: ReadSignal<usize>,
) -> impl IntoElement {
    let word = move || hunk.with(|hunk| format!("{}", hunk.ordinal + 1));
    let label =
        move || hunk.with(|hunk| SharedString::from(S::Hunk(hunk.ordinal + 1).text(language)));
    let digest_text = move || {
        let decided = hunk.with(|hunk| now.with(|now| now.decision(hunk.change_id)));
        let digest_line = hunk.with(|hunk| digest(&hunk.rationale, DIGEST_CHARS));
        match decided {
            None => digest_line,
            Some(true) => format!("{digest_line} · {}", S::Accepted.text(language)),
            Some(false) => format!("{digest_line} · {}", S::Rejected.text(language)),
        }
    };
    let colour = move || match hunk.with(|hunk| now.with(|now| now.decision(hunk.change_id))) {
        None => tokens::palette().ember,
        Some(true) => tokens::palette().ink_rest,
        Some(false) => tokens::palette().ink_caption,
    };
    prims::press_feedback(
        view()
            .label(label)
            .focusable(true)
            .cursor_pointer()
            .on_press(move || state.revision_move_to(index.get()))
            .w_full()
            .flex_row()
            .items_center()
            .gap(px(SPACE_3))
            .child(
                view().w(px(24.0)).child(
                    text(word)
                        .font_family(tokens::FONT_UI)
                        .text_size(px(tokens::TYPE_UI))
                        .line_height(px(tokens::TYPE_UI_LINE))
                        .text_color(move || tokens::palette().ink_caption),
                ),
            )
            .child(
                text(digest_text)
                    .font_family(tokens::FONT_UI)
                    .text_size(px(tokens::TYPE_UI))
                    .line_height(px(tokens::TYPE_UI_LINE))
                    .text_color(colour),
            ),
    )
}

fn cannot_apply(state: &AppState, hunk: &RevisionHunkView) -> bool {
    !hunk.accepted.get() && state.revision_hunk_part_changed(hunk.ordinal)
}

pub(super) fn hunk_lines(text: &str) -> Vec<SharedString> {
    text.lines()
        .map(|line| SharedString::from(line.to_owned()))
        .collect()
}

pub(super) fn digest(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}
