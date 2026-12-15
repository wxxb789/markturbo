use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::{
    i18n::{self, Key},
    state::{AppState, RevisionDecisions, RevisionHunkView},
    ui::{
        prims,
        tokens::{self, SPACE_1, SPACE_2, SPACE_3},
    },
};

use super::copy::S;

/// Pinned footer beneath the hunks scroll view: progress pips, decided count,
/// `Undo`, not-applied hint, `Done`, `Copy`, and `Close`.
pub(super) fn decisions(
    state: AppState,
    language: Language,
    hunks: Signal<Vec<RevisionHunkView>>,
    now: Signal<RevisionDecisions>,
) -> impl IntoElement {
    let undo_state = state.clone();
    let copy_state = state.clone();
    let close_state = state.clone();
    let done_state = state;
    view()
        .test_id("revision-decisions")
        .flex_col()
        .w_full()
        .gap(px(SPACE_2))
        .child(
            view()
                .flex_row()
                .items_center()
                .flex_wrap()
                .w_full()
                .gap(px(SPACE_3))
                .child(
                    view()
                        .test_id("revision-pips")
                        .flex_row()
                        .items_center()
                        .gap(px(SPACE_1))
                        .child(each(
                            move || hunks.get(),
                            |hunk: &RevisionHunkView| hunk.ordinal,
                            move |hunk: ReadSignal<RevisionHunkView>, _| {
                                view().w(px(4.0)).h(px(4.0)).bg(move || {
                                    let decided = hunk.with(|hunk| {
                                        now.with(|now| now.decision(hunk.change_id).is_some())
                                    });
                                    if decided {
                                        tokens::palette().ink
                                    } else {
                                        tokens::palette().ink_faint
                                    }
                                })
                            },
                        )),
                )
                .child(tokens::mono_count(prims::rest(move || {
                    let (decided, all) = counts(&hunks, &now);
                    S::Decided(decided, all).text(language)
                })))
                .child(when(
                    move || now.with(|now| now.has_decisions()),
                    move || {
                        let state = undo_state.clone();
                        prims::quiet_action("revision-undo", S::Undo.text(language), move || {
                            let _ = state.revision_undo();
                        })
                    },
                ))
                .child(when(
                    move || {
                        let (decided, all) = counts(&hunks, &now);
                        decided < all
                    },
                    move || {
                        prims::faint(move || {
                            let (decided, all) = counts(&hunks, &now);
                            S::NotApplied(all - decided).text(language)
                        })
                    },
                )),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_start()
                .w_full()
                .gap(px(SPACE_3))
                .child(done_action(done_state, language, hunks, now))
                .child(prims::quiet_action(
                    "revision-copy",
                    S::Copy.text(language),
                    move || copy_approved(&copy_state, language),
                ))
                .child(prims::quiet_action(
                    "revision-close",
                    i18n::t(language, Key::Close),
                    move || {
                        close_state.close_review();
                        close_state.focus_editor();
                    },
                )),
        )
}

fn done_action(
    state: AppState,
    language: Language,
    hunks: Signal<Vec<RevisionHunkView>>,
    now: Signal<RevisionDecisions>,
) -> impl IntoElement {
    let fresh = state.clone();
    let all_decided = move || {
        let (decided, all) = counts(&hunks, &now);
        decided == all
    };
    let quiet_state = state.clone();
    let primary_state = state;
    when(move || fresh.revision_is_stale(), move || view().h(px(0.0))).otherwise(move || {
        let all_decided = all_decided;
        let primary_state = primary_state.clone();
        let quiet_state = quiet_state.clone();
        view()
            .flex_row()
            .items_center()
            .gap(px(SPACE_2))
            .child(
                when(all_decided, move || {
                    let state = primary_state.clone();
                    prims::primary_action("revision-done", S::Done.text(language), move || {
                        state.revision_done()
                    })
                })
                .otherwise(move || {
                    let state = quiet_state.clone();
                    prims::quiet_action("revision-done", S::Done.text(language), move || {
                        state.revision_done()
                    })
                }),
            )
            .child(prims::kbd("Ctrl+Enter"))
    })
}

fn counts(
    hunks: &Signal<Vec<RevisionHunkView>>,
    now: &Signal<RevisionDecisions>,
) -> (usize, usize) {
    hunks.with(|hunks| now.with(|now| now.counts(hunks)))
}

pub(super) fn key_hints(language: Language) -> impl IntoElement {
    let pair = |key: &'static str, label: S| {
        view()
            .flex_row()
            .items_center()
            .gap(px(SPACE_1))
            .child(prims::kbd(key))
            .child(prims::faint(label.text(language)))
    };
    view()
        .test_id("revision-keys")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(SPACE_3))
        .child(pair("A", S::Accept))
        .child(pair("R", S::Reject))
        .child(pair("J / K", S::Move))
        .child(pair("Ctrl+Z", S::Undo))
}

fn copy_approved(state: &AppState, language: Language) {
    if let Some(text) = state.revision_approved_text() {
        drop(set_clipboard_text(text.to_string()));
        state.notify_at(
            crate::state::StatusSurface::Review,
            crate::state::StatusKind::Success,
            S::Copied.text(language),
        );
    }
}
