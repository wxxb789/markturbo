//! Owner lane: revision.
//!
//! The field during an approved revision: the proposed hunks, one of them
//! docked in the reading position with its old text struck cold and its new
//! text a hot proposal, the others as single ember lines, and the decision
//! row — `Accept` / `Reject` on the current hunk (`A` / `R`), one pip per hunk
//! reading `n of m decided`, `Undo` (`Ctrl+Z`) and `Done`.
//!
//! A decision writes its text at once. `Accept` puts the replacement in the
//! column in the same frame the proposal extinguishes (the struck words are
//! gone with it); `Reject` writes nothing. `Undo` takes the last decision back
//! together with its text — the reviewed bytes of that hunk, exactly — and
//! repeated `Undo` walks further back.
//! The state's ledger applies every decision and keeps later hunks correct
//! after a length change. This field never saves; it only marks the tab dirty.
//!
//! `Ctrl+Z` belongs to whoever has the keyboard: while the source editor (or
//! any text input) has the focus, the editor's own undo wins and takes back
//! its last edit — an accepted replacement included, which the ledger then
//! reads as the user's edit of that part. Everywhere else — the field, its
//! buttons, nothing focused — `Ctrl+Z` is this field's `Undo`. The `Undo`
//! button is always this field's.
//!
//! Contract: [`AppState::revision_field_open`] says the field belongs to the revision (it outranks
//! the review field, because a revision runs inside a review); [`field`] draws
//! it. The other half — the removed words struck cold in the column — is
//! [`column_decorations`], which `ui::document` merges into the editor's
//! decorations; it reads [`decision`], because the state's per-change signal
//! alone cannot tell a rejected change from one still to be judged. Accepted
//! words need no mark: once written they are plain ink.
//!
//! `Copy` puts the approved result — the document as it stands, every
//! accepted change in it and nothing else of the proposal — on the clipboard,
//! without touching the editor, the dirty flag or the file.
//!
//! Old and new are always on screen together — no modifier key, no hover — so
//! the hunk is judged without leaving the field. The current proposal is this
//! state's one HOT item ([`Heat`] pinned at 1.0 rather than cooling, then
//! extinguished when it is decided, which leaves it docked and plain until
//! the next undecided hunk takes its place); the other hunks are ember lines.
//! Both sides of the docked hunk are complete; a tall one scrolls in place.
//! `Accept` cannot write hidden or mismatched text.
//!
//! The decision log and the reading position live in the tab's session
//! ([`RevisionDecisions`]), kept with the tab's hunks and ledger by the
//! state; a decision is recorded only once the state has written (or
//! refused) its text, so a change's state signal is `true` exactly when the
//! session's last decision on it is an accept. `Done`
//! ([`AppState::finish_revision`]) writes nothing more: the accepted changes
//! are already in, and the undecided ones are discarded — never written —
//! with `n not applied`. Nothing in this file mutates the document except
//! through the state.

use mt_core::settings::Language;
use nsh_base::editor::EditorDecoration;
use nsh_core::{PropertyValue, StyleKey, TextDecoration, element::Style, keymap::When, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, RevisionDecisions, RevisionHunkView, Tab},
    ui::{
        glow,
        motion::Heat,
        prims, review, room, titlebar,
        tokens::{self, SPACE_1, SPACE_2, SPACE_3},
    },
};

/// The tallest the docked hunk's own text gets before it scrolls: about
/// fourteen source lines. The rest is reached by scrolling, never hidden
/// from an `Accept`.
const HUNK_VIEW_MAX_H: f32 = 360.0;
/// The longest one-line digest of a rationale, in characters.
const DIGEST_CHARS: usize = 72;

// ─── copy ─────────────────────────────────────────────────────────────────

/// The revision field's own copy, in English and Simplified Chinese. A
/// missing translation does not compile: both tables are exhaustive matches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum S {
    Accept,
    Reject,
    Accepted,
    Rejected,
    Undo,
    Done,
    Decided(usize, usize),
    NotApplied(usize),
    CannotApply,
    OtherDocument,
    ReviewAgain,
    Move,
    Copy,
    Copied,
    Dismiss,
    Hunk(usize),
    Proposed,
}

impl S {
    fn text(self, language: Language) -> String {
        match language {
            Language::English => match self {
                S::Accept => "Accept".to_owned(),
                S::Reject => "Reject".to_owned(),
                S::Accepted => "Accepted".to_owned(),
                S::Rejected => "Rejected".to_owned(),
                S::Undo => "Undo".to_owned(),
                S::Done => "Done".to_owned(),
                S::Decided(n, m) => format!("{n} of {m} decided"),
                S::NotApplied(n) => format!("{n} not applied"),
                S::CannotApply => {
                    "Can't apply — this section was edited since the review.".to_owned()
                }
                S::OtherDocument => "This Revision belongs to another document".to_owned(),
                S::ReviewAgain => "Review again".to_owned(),
                S::Move => "Move".to_owned(),
                S::Copy => "Copy".to_owned(),
                S::Copied => "Approved result copied to the clipboard.".to_owned(),
                S::Dismiss => "Dismiss".to_owned(),
                S::Hunk(n) => format!("Revision hunk {n}"),
                S::Proposed => "Proposed text".to_owned(),
            },
            Language::Chinese => match self {
                S::Accept => "接受".to_owned(),
                S::Reject => "拒绝".to_owned(),
                S::Accepted => "已接受".to_owned(),
                S::Rejected => "已拒绝".to_owned(),
                S::Undo => "撤销".to_owned(),
                S::Done => "完成".to_owned(),
                S::Decided(n, m) => format!("已决定 {n} / {m}"),
                S::NotApplied(n) => format!("{n} 项未应用"),
                S::CannotApply => "无法应用——此段落自审查后已被修改。".to_owned(),
                S::OtherDocument => "此修订属于另一个文档".to_owned(),
                S::ReviewAgain => "重新审查".to_owned(),
                S::Move => "切换".to_owned(),
                S::Copy => "复制".to_owned(),
                S::Copied => "已将批准后的文本复制到剪贴板。".to_owned(),
                S::Dismiss => "关闭提示".to_owned(),
                S::Hunk(n) => format!("修订片段 {n}"),
                S::Proposed => "建议的文本".to_owned(),
            },
        }
    }
}

/// The column's marks for `tab`: every hunk still to be judged has its
/// removed words struck cold — a 1px strike and underline in the palette's
/// removed colour, the glyphs keeping their ink. An accepted hunk is plain
/// text already and a rejected one loses its marks; a hunk an edit touched
/// has no place to mark. The places are the state's ledger's, never a
/// search for the old text. Reads signals only, so the editor's binding
/// follows every decision and edit.
pub fn column_decorations(state: &AppState, tab: &Tab) -> Vec<EditorDecoration> {
    let hunks = state.revision_hunks.get();
    if hunks.is_empty() {
        return Vec::new();
    }
    // Reading the decisions subscribes, so the marks follow every decision.
    let decided = state.revision_decisions.with(|now| now.synced(&hunks));
    let removed = removed_style();
    tab.text.with(|text| {
        hunks
            .iter()
            .filter(|hunk| !hunk.accepted.get() && decided.decision(hunk.change_id).is_none())
            .filter_map(|hunk| state.revision_hunk_range(tab.id, hunk.ordinal))
            .filter_map(|range| glow::positions(text, range.start, range.end))
            .map(|range| {
                // `EditorDecoration` is `#[non_exhaustive]`: a default and
                // its fields, not a literal.
                let mut decoration = EditorDecoration::default();
                decoration.range = range;
                decoration.style = Some(removed.clone());
                decoration
            })
            .collect()
    })
}

/// The cold strike on removed words, as declarations the editor replays.
fn removed_style() -> Style {
    let lines = TextDecoration {
        underline: true,
        line_through: true,
    };
    Style::default()
        .with(
            StyleKey::TextDecorationLine,
            PropertyValue::TextDecoration(Some(lines)),
        )
        .with(
            StyleKey::TextDecorationColor,
            PropertyValue::Color(Some(tokens::palette().removed)),
        )
        .with(
            StyleKey::TextDecorationThickness,
            PropertyValue::OptPoints(Some(px(tokens::HAIRLINE))),
        )
}

// ─── the surface ──────────────────────────────────────────────────────────

/// The revision field.
pub fn field(state: AppState, language: Language) -> impl IntoElement {
    let hunks = state.revision_hunks;
    let status = state.revision_status;
    let busy_state = state.clone();
    let now = state.revision_decisions;
    let heat = Heat::cold();

    bind_keys(&state, heat.clone());
    bind_busy_escape(&state);
    watch_heat(hunks, now, heat.clone());

    let stale_state = state.clone();
    let stale_action = state.clone();
    let done_key_state = state.clone();
    let done_key_gate = state.clone();
    let outcome_state = state.clone();
    let rows_state = state.clone();
    let decisions_state = state.clone();
    let cancel_state = state.clone();

    view()
        .test_id("revision-field")
        .w_full()
        .h(move || px(field_height()))
        .flex_shrink(1.0)
        .min_h(px(0.0))
        .flex_col()
        .gap(px(SPACE_3))
        // The proposal belongs to a tab not on screen: nothing here can be
        // decided into this one.
        .child(when(
            move || {
                !stale_state.revision_hunks.with(|hunks| hunks.is_empty())
                    && stale_state.revision_is_stale()
            },
            move || {
                let state = stale_action.clone();
                view()
                    .test_id("revision-stale")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_3))
                    .child(prims::ink(S::OtherDocument.text(language)))
                    .child(prims::primary_action(
                        "revision-review-again",
                        S::ReviewAgain.text(language),
                        move || state.start_review(),
                    ))
            },
        ))
        // The state's own line: ready, failed, applied, refused.
        .child(when(
            move || status.get().is_some(),
            move || outcome(outcome_state.clone(), language),
        ))
        .child(when(
            move || busy_state.revision_busy(),
            move || {
                let state = cancel_state.clone();
                view()
                    .test_id("revision-busy")
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(SPACE_3))
                    .child(prims::rest(i18n::t(language, Key::Revising)))
                    .child(prims::quiet_action(
                        "revision-cancel",
                        i18n::t(language, Key::Cancel),
                        move || {
                            review::cancel_active_revision(&state);
                            state.focus_editor();
                        },
                    ))
                    .child(prims::kbd("Esc"))
            },
        ))
        // The hunks, the current one docked in the reading position: the
        // whole proposal scrolls, so the rows can always reach the decision
        // row under them.
        .child(when(
            move || hunks.with(|hunks| !hunks.is_empty()),
            move || rows(rows_state.clone(), language, hunks, now, heat.clone()),
        ))
        // Pips, the count, Undo and the actions — pinned under the scroll.
        .child(when(
            move || hunks.with(|hunks| !hunks.is_empty()),
            move || decisions(decisions_state.clone(), language, hunks, now),
        ))
        .child(when(
            move || hunks.with(|hunks| !hunks.is_empty()),
            move || key_hints(language),
        ))
        // `Done`'s key (`Ctrl+Enter`, the app's one binding of it), bound
        // again while there is something it could apply, so it is newer than
        // any binding made before the proposal came; in every other state the
        // keystroke is `Review`'s, and a stale proposal has nothing to apply.
        // The binding lives and dies with this region, which is out of the
        // flex flow.
        .child(when(
            move || done_key_gate.revision_done_applies(),
            move || {
                let state = done_key_state.clone();
                effect(move || titlebar::bind_mod_enter(&state));
                view().absolute().pointer_events(PointerEvents::None)
            },
        ))
}

/// The field's height in points: the window under the title row, so the
/// docked reading position can sit at its vertical centre.
fn field_height() -> f32 {
    (window().height.0 - tokens::TITLE_ROW_H).max(0.0)
}

/// The state's outcome line — ready, failed, applied, refused — and, when
/// there are no hunks to look at, the way out of it.
fn outcome(state: AppState, language: Language) -> impl IntoElement {
    let status_state = state.clone();
    let condition_state = state.clone();
    let close_state = state.clone();
    let discarded = state.revision_not_applied;
    let error = state.revision_status_error;
    view()
        .flex_row()
        .items_center()
        // The outcome, what `Done` discarded and the way out wrap in a
        // narrow field rather than run past its edge.
        .flex_wrap()
        .gap(px(SPACE_3))
        .child(
            prims::rest(move || status_state.revision_status.get().unwrap_or_default()).text_color(
                move || {
                    if error.get() {
                        tokens::palette().danger
                    } else {
                        tokens::palette().ink_rest
                    }
                },
            ),
        )
        // What `Done` discarded undecided: never written.
        .child(when(
            move || discarded.get() > 0,
            move || {
                tokens::mono_count(prims::faint(move || {
                    S::NotApplied(discarded.get()).text(language)
                }))
            },
        ))
        .child(when(
            move || {
                condition_state
                    .revision_hunks
                    .with(|hunks| hunks.is_empty())
            },
            move || {
                let state = close_state.clone();
                prims::quiet_action("revision-dismiss", S::Dismiss.text(language), move || {
                    dismiss(&state);
                    state.focus_editor();
                })
            },
        ))
}

// ─── the hunks ────────────────────────────────────────────────────────────

/// The hunk rows, in a scroll view that centres them when they fit and keeps
/// the docked one in view when they do not: the docked proposal in the
/// reading position, one line per other hunk above and below it.
fn rows(
    state: AppState,
    language: Language,
    hunks: Signal<Vec<RevisionHunkView>>,
    now: Signal<RevisionDecisions>,
    heat: Heat,
) -> impl IntoElement {
    let list_state = state.clone();
    // The rows sit at the reading position's centre while they fit, and
    // scroll (each row revealed when it is docked) when they do not. The
    // viewport is the scroll view's own.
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
                        // The item arrives as a signal that follows its row: a row's
                        // key can outlive one proposal (revision numbering restarts),
                        // so every piece of content is bound, never copied out here.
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
                        // The reading position is kept in view: the docked row is
                        // asked of the scroll view around it whenever it changes.
                        let row_ref = element_ref();
                        let reveal = move || {
                            hunks.with(|hunks| now.with(|now| now.docked(hunks)))
                                == Some(index.get())
                        };
                        effect(move || {
                            if reveal() {
                                // `J`/`K` stepping stays instant: the docked row
                                // lands at the reading position in the press's
                                // own frame, never scrolling behind the steps.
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

/// The hunk in the reading position: the model's reason, the old text struck
/// cold, the new text (hot while the hunk is undecided, plain ink once it is
/// decided), and the decision on it. The text scrolls; the decision never
/// does.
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
    let before_lines = move || {
        hunk.with(|hunk| {
            hunk_lines(&hunk.before)
                .into_iter()
                .enumerate()
                .collect::<Vec<(usize, SharedString)>>()
        })
    };
    let after_lines = move || {
        hunk.with(|hunk| {
            hunk_lines(&hunk.after)
                .into_iter()
                .enumerate()
                .collect::<Vec<(usize, SharedString)>>()
        })
    };
    let accept_state = state.clone();
    let reject_state = state;
    // The new text's colour follows the one heat: hot while the hunk waits to
    // be judged, and settling through ember to plain ink once it is. Every
    // line owns its binding (a row's element outlives this call, so it cannot
    // borrow one).
    view()
        .test_id("revision-proposal")
        .relative()
        .w_full()
        .flex_col()
        .gap(px(SPACE_3))
        .child(halo_off_the_pointer(heat))
        .child(
            // Both sides are complete; a tall hunk scrolls here rather than
            // hiding text from the Accept under it.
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
                                // A labelled group whose lines are its text
                                // children: what a screen reader reads as the
                                // proposal.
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
                                                    // The palette's added colour,
                                                    // with the settling heat bound
                                                    // over it.
                                                    .text_color(move || {
                                                        tokens::palette().added
                                                    })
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

/// The proposal's halo, off the pointer: it bleeds past this box, and a press
/// in the band it covers belongs to the line under it — the row above the
/// docked hunk stays clickable. The plate carries the glow and takes no
/// presses itself.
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

// ─── the decision row ─────────────────────────────────────────────────────

/// The footer, pinned under the hunks' scroll view so it is reachable
/// however many hunks the proposal holds: pips (one per hunk, lit when its
/// change is decided) reading the count with `Undo` and the not-applied
/// hint, then the actions — `Close` always, and `Done` (whose key is
/// `Ctrl+Enter`) unless the proposal is stale.
fn decisions(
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
                            state.revision_undo()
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

/// `Done`: absent while the proposal is stale (nothing here can apply), the
/// quiet action while hunks wait to be judged, and the field's one next
/// action once every hunk is decided.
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
    let primary_state = state.clone();
    // The condition is a closure: staleness follows the tab's revision, so an
    // edit while the field is up must take `Done` away with it.
    when(move || fresh.revision_is_stale(), move || view().h(px(0.0))).otherwise(move || {
        // Fresh handles for this call: a region asks for its branch again
        // whenever a condition flips, so the copies it captures stay with it.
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

/// The decided hunk count and the total, without cloning the proposal.
fn counts(
    hunks: &Signal<Vec<RevisionHunkView>>,
    now: &Signal<RevisionDecisions>,
) -> (usize, usize) {
    hunks.with(|hunks| now.with(|now| now.counts(hunks)))
}

/// The key hints, quietly, under the decision row.
fn key_hints(language: Language) -> impl IntoElement {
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

// ─── keys ─────────────────────────────────────────────────────────────────

/// `A` / `R` decide the current hunk, `J` / `K` move between them, and
/// `Ctrl+Z` takes the last decision back — all while no text input has the
/// keyboard focus, so the document stays fully editable. The bindings exist
/// only while a proposal is on screen and no consent card is modal: with no
/// hunks there is nothing for them to do, and under a card the card's own
/// keys are the only ones that act.
fn bind_keys(state: &AppState, heat: Heat) {
    let state = state.clone();
    effect(move || {
        if state.revision_hunks.get().is_empty() || state.consent_open() {
            return;
        }
        let keys = state.clone();
        let accept = heat.clone();
        on_key("a", move |_| decide(&keys, &accept, true));
        let keys = state.clone();
        let reject = heat.clone();
        on_key("r", move |_| decide(&keys, &reject, false));
        let keys = state.clone();
        on_key("j", move |_| keys.revision_move_by(1));
        let keys = state.clone();
        on_key("k", move |_| keys.revision_move_by(-1));
        let keys = state.clone();
        on_key("ctrl+z", move |_| keys.revision_undo());
    });
}

/// `Esc` cancels a Revision in flight, wherever the focus is.
fn bind_busy_escape(state: &AppState) {
    let state = state.clone();
    effect(move || {
        if !state.revision_busy() {
            return;
        }
        let keys = state.clone();
        on_key_with(
            "escape",
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_| {
                room::escape(&keys);
            },
        );
    });
}

// ─── actions ──────────────────────────────────────────────────────────────

/// Make the current hunk's decision — the state records it and writes its
/// text; the docked proposal extinguishes while the state brings the next
/// undecided hunk into the reading position.
fn decide(state: &AppState, heat: &Heat, accepted: bool) {
    if state.revision_decide(accepted) {
        heat.extinguish();
    }
}

/// `Copy`: the approved result on the clipboard. Nothing else changes — not
/// the editor, not the dirty flag, not the file.
fn copy_approved(state: &AppState, language: Language) {
    if let Some(text) = state.revision_approved_text() {
        drop(set_clipboard(text.to_string()));
        state.notify_at(
            crate::state::StatusSurface::Review,
            crate::state::StatusKind::Success,
            S::Copied.text(language),
        );
    }
}

/// Dismiss the outcome text on screen: it is consumed, so the next outcome
/// opens the field again however it reads — an identical failure included
/// (the state writes it again without ever going back to nothing).
fn dismiss(state: &AppState) {
    state.revision_status.set(None);
    state.revision_not_applied.set(0);
}

// ─── heat ─────────────────────────────────────────────────────────────────

/// Keeps the heat on what the field is asking to be judged: ignite when an
/// undecided hunk comes into the reading position (`J` / `K`, a row press, or
/// the advance after a decision), extinguish the moment it is decided — the
/// settled docked block then reads through ember to plain ink.
fn watch_heat(hunks: Signal<Vec<RevisionHunkView>>, now: Signal<RevisionDecisions>, heat: Heat) {
    let last = std::rc::Rc::new(std::cell::Cell::new((usize::MAX, usize::MAX)));
    effect(move || {
        let key = hunks.with(|hunks| {
            now.with(|now| {
                (
                    now.current(hunks).unwrap_or(usize::MAX),
                    now.counts(hunks).0,
                )
            })
        });
        let hot = hunks.with(|hunks| now.with(|now| now.undecided(hunks)));
        let previous = last.replace(key);
        if !hot {
            heat.extinguish();
            return;
        }
        if previous == key {
            return;
        }
        // The docked proposal is this state's one HOT item: it ignites and
        // stays hot, like the current question in a review.
        heat.ignite_hold();
    });
}

// ─── the document ─────────────────────────────────────────────────────────

/// Whether the hunk cannot be accepted because the user edited the part of
/// the document it covers (the state's ledger says so). An accepted hunk is
/// not refused here: its text is already in.
fn cannot_apply(state: &AppState, hunk: &RevisionHunkView) -> bool {
    !hunk.accepted.get() && state.revision_hunk_part_changed(hunk.ordinal)
}

// ─── text helpers ─────────────────────────────────────────────────────────

/// Every line of one side of a hunk: nothing is cut here, a tall side
/// scrolls in the field. Nothing to show (an insertion has no old text) is an
/// empty vector.
fn hunk_lines(text: &str) -> Vec<SharedString> {
    text.lines()
        .map(|line| SharedString::from(line.to_owned()))
        .collect()
}

/// The first line of `text`, cut to `max` characters on a character boundary.
fn digest(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    if line.chars().count() <= max {
        return line.to_owned();
    }
    let mut cut: String = line.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    /// The probe document every two-change proposal reads.
    const PROBE_TEXT: &str = "compiles but no check\n";

    // A second document and its own two-change proposal, for the cross-tab
    // probes.
    const OTHER_TEXT: &str = "draft but unchecked\n";
    const OTHER_CHANGES: &[(&str, &str, &str)] = &[
        ("Tighten the draft.", "draft but", "draft, but"),
        ("Name the state.", "unchecked", "checked"),
    ];

    /// The two-change proposal over `PROBE_TEXT`: (reason, old, new).
    const TWO_CHANGES: &[(&str, &str, &str)] = &[
        ("Tighten the promise.", "compiles but", "compiles, but"),
        ("Name the check.", "no check", "one check"),
    ];

    /// A second proposal over the document after the first one's accept:
    /// same ordinals and change ids (the core numbers them per proposal from
    /// zero), other content.
    const REPLACEMENT_CHANGES: &[(&str, &str, &str)] = &[
        ("Another take.", "compiles, but", "compiles cleanly"),
        ("Second take.", "no check", "two checks"),
    ];

    /// Both sides of one hunk with more lines than the docked position shows
    /// at once.
    fn tall_sides() -> (String, String) {
        let side = |word: &str| {
            (1..=20)
                .map(|line| format!("{word} line {line}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        (side("old"), side("new"))
    }

    /// A proposal as large as the core allows a list of rows to be: the
    /// document and its changes.
    fn many_changes() -> (String, Vec<(String, String, String)>) {
        let source = (0..40).map(|index| format!("old {index}\n")).collect();
        let changes = (0..40)
            .map(|index| {
                (
                    format!("Reason {index}."),
                    format!("old {index}\n"),
                    format!("new {index}\n"),
                )
            })
            .collect();
        (source, changes)
    }

    /// Present a validated proposal over `source` — one change per
    /// `(reason, old, new)`, at the old text's first place — as a real
    /// Revision arrives: through the state, which places it in the tab on
    /// screen.
    fn present(state: &AppState, source: &str, changes: &[(&str, &str, &str)]) {
        use mt_core::review::{
            ByteRange, SourceSnapshot,
            revision::{RevisionChange, RevisionEdit, RevisionLimits, RevisionProposal},
        };
        let changes = changes
            .iter()
            .map(|&(reason, before, after)| {
                let start = source.find(before).expect("the old text is in the source") as u64;
                let range = ByteRange::new(start, start + before.len() as u64).expect("a range");
                RevisionChange::new(reason, vec![RevisionEdit::new(range, before, after)])
            })
            .collect();
        let proposal = RevisionProposal::validate(
            source,
            SourceSnapshot::new(0, 0),
            changes,
            RevisionLimits::default(),
        )
        .expect("a valid proposal");
        state.present_revision(proposal);
    }

    /// A rationale long enough to wrap at the docked proposal's width.
    const WRAPPING_RATIONALE: &str = "Make the promise keep its subject and its verb: the first clause reads as two \
         sentences joined without a mark, so name the condition the compile relies on and \
         keep the promise to one line for a reader who arrives without the diff in front of \
         them.";

    #[component]
    fn LongRationaleProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(
            &state,
            PROBE_TEXT,
            &[(WRAPPING_RATIONALE, "compiles but", "compiles, but")],
        );
        field(state, Language::English)
    }

    #[test]
    fn a_long_revision_rationale_wraps_instead_of_clipping() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            LongRationaleProbe,
        >()))
        .expect("start the long rationale probe");
        app.wait_for("id:revision-proposal")
            .expect("the docked proposal");
        let node = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.text == WRAPPING_RATIONALE)
            })
            .expect("the rationale's line");
        assert!(
            node.bounds.size.height.0 >= 2.0 * tokens::TYPE_UI_LINE,
            "the rationale lays out at least two lines: {:?}",
            node.bounds
        );
    }

    /// The two-change proposal, then an edit inside the first change's old
    /// text, made as the editor makes one.
    #[component]
    fn ChangedBaseProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        if let Some(tab) = state.active_tab() {
            tab.text.set(SharedString::from(
                "compiles, yet no check
",
            ));
            tab.revision.update(|revision| *revision += 1);
            state.note_edit(tab.id);
        }
        field(state, Language::English)
    }

    #[test]
    fn a_changed_base_refuses_the_hunk() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ChangedBaseProbe>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the field");
        app.wait_for("id:revision-proposal-blocked")
            .expect("the edited hunk says it cannot apply");
        assert!(app.shows(&S::CannotApply.text(Language::English)));
        assert!(
            app.screen()
                .matches("id:revision-accept")
                .expect("the selector"),
            "Accept stays in the row: {:?}",
            app.screen().texts()
        );
        assert!(
            app.press("id:revision-accept").is_err(),
            "the unavailable Accept cannot be pressed"
        );
        app.press_key("a").expect("press A");
        let mut moved = Duration::ZERO;
        while moved < Duration::from_millis(200) {
            moved += app
                .next_frame(Duration::from_millis(100))
                .expect("a decision would land by now");
        }
        assert!(app.shows("0 of 2 decided"), "A decided nothing");

        // The untouched hunk is still where the edit left it, and accepts.
        app.press_key("j").expect("press J");
        app.wait_for("id:revision-accept")
            .expect("the untouched hunk can be accepted");
        assert!(!app.shows(&S::CannotApply.text(Language::English)));
    }

    /// The two-change proposal, then another document comes on screen: the
    /// proposal stays in its own tab's session, and returning shows it again.
    #[component]
    fn OtherDocumentProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        let first = state.active.get().expect("the first tab");
        present(&state, PROBE_TEXT, TWO_CHANGES);
        open_probe_document(&state, PROBE_TEXT);
        let other_empty = signal(state.revision_hunks.get_untracked().is_empty());
        state.set_active(first);
        let live_again = signal(!state.revision_hunks.get_untracked().is_empty());
        view()
            .flex_col()
            .w(px(760.0))
            .h(px(720.0))
            .child(
                text(move || {
                    format!(
                        "other empty: {} live again: {}",
                        other_empty.get(),
                        live_again.get()
                    )
                })
                .test_id("revision-other-doc-state"),
            )
            .child(field(state, Language::English))
    }

    #[test]
    fn a_proposal_stays_with_its_own_document() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            OtherDocumentProbe,
        >()))
        .expect("start the field");
        app.wait_for("text:other empty: true live again: true")
            .expect("the proposal left the tab it does not belong to");
        app.wait_for("id:revision-accept")
            .expect("returning shows the proposal again");
        assert!(
            !app.shows(&S::OtherDocument.text(Language::English)),
            "no cross-document proposal ever shows"
        );
        assert!(
            !app.shows("Stale — edited after review"),
            "nothing was edited after the review"
        );
        app.press("id:revision-accept")
            .expect("the proposal accepts on its own document");
    }

    // A second document with its own proposal, finished (a status and no
    // hunks), and the routing the shell gives the field: the decision stack
    // follows the tab that made it.
    #[component]
    fn CrossTabDecisionsProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        let a = state.active.get().expect("A");
        open_probe_document(&state, OTHER_TEXT);
        present(&state, OTHER_TEXT, OTHER_CHANGES);
        state.finish_revision(2);
        let b = state.active.get().expect("B");
        state.set_active(a);
        let open_b = state.clone();
        let open_a = state.clone();
        let field_state = state.clone();
        view()
            .flex_col()
            .w(px(760.0))
            .h(px(720.0))
            .child(
                view()
                    .test_id("probe-open-b")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| open_b.set_active(b))
                    .child(prims::rest("Open B")),
            )
            .child(
                view()
                    .test_id("probe-open-a")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| open_a.set_active(a))
                    .child(prims::rest("Open A")),
            )
            .child(field(field_state, Language::English))
    }

    #[test]
    fn decisions_stay_with_the_tab_that_made_them() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<CrossTabDecisionsProbe>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the probe");
        app.wait_for("id:revision-field").expect("the field");
        app.wait_for("text:0 of 2 decided").expect("A's hunks");
        app.press_key("a").expect("accept the docked hunk on A");
        app.wait_for("text:1 of 2 decided").expect("A decided one");
        app.next_frame(Duration::from_millis(150))
            .expect("the advance settles");

        // B finished its revision: it shows a status and no proposal, as it
        // does after Done. Showing it must not take A's decisions with it.
        app.press("id:probe-open-b").expect("B");
        app.wait_for("text:No changes were approved — the document is unchanged.")
            .expect("B's finished revision is shown");
        app.press("id:probe-open-a").expect("back to A");
        app.wait_for("text:1 of 2 decided")
            .expect("A's decision survived B");
        app.press_key("ctrl+z").expect("undo on A");
        app.wait_for("text:0 of 2 decided")
            .expect("Undo took A's decision back");
    }

    // A proposal with controls that open and clear a consent card: the
    // Revision keys are inert while one waits, and come back when it goes.
    #[component]
    fn ConsentGatedKeysProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        let open_state = state.clone();
        let clear_state = state.clone();
        let field_state = state.clone();
        view()
            .flex_col()
            .w(px(760.0))
            .h(px(720.0))
            .child(
                view()
                    .test_id("probe-waiting-consent")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| {
                        open_state.show_bare_consent_for_test(
                            crate::state::RequestKind::Translation,
                            "disclosure text",
                        );
                    })
                    .child(prims::rest("Wait for consent")),
            )
            .child(
                view()
                    .test_id("probe-consent-gone")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| clear_state.clear_consent_for_test())
                    .child(prims::rest("Drop consent")),
            )
            .child(field(field_state, Language::English))
    }

    #[test]
    fn revision_keys_wait_for_a_consent_card_and_come_back() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConsentGatedKeysProbe>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the probe");
        app.wait_for("id:revision-field").expect("the field");
        app.wait_for("text:0 of 2 decided").expect("the hunks");

        // A decision before the card: the keys are the field's.
        app.press_key("a").expect("accept the docked hunk");
        app.wait_for("text:1 of 2 decided").expect("one decided");
        app.next_frame(Duration::from_millis(16))
            .expect("the advance settles");

        // While the card waits, the keys do nothing: `A` does not decide
        // the second hunk, and Undo does not take the first decision back.
        app.press("id:probe-waiting-consent")
            .expect("wait for consent");
        app.press_key("a").expect("A under the card");
        let mut moved = Duration::ZERO;
        while moved < Duration::from_millis(200) {
            moved += app
                .next_frame(Duration::from_millis(100))
                .expect("a decision would land by now");
        }
        assert!(
            app.shows("1 of 2 decided"),
            "A under the card decided the second hunk"
        );
        app.press_key("ctrl+z").expect("Undo under the card");
        let mut moved = Duration::ZERO;
        while moved < Duration::from_millis(200) {
            moved += app
                .next_frame(Duration::from_millis(100))
                .expect("an undo would land by now");
        }
        assert!(
            app.shows("1 of 2 decided"),
            "Undo under the card took the first decision back"
        );

        // The card goes: the keys are the field's again.
        app.press("id:probe-consent-gone")
            .expect("drop the consent");
        app.press_key("a").expect("accept with the card gone");
        app.wait_for("text:2 of 2 decided")
            .expect("the keys came back");
        app.press_key("ctrl+z").expect("undo with the card gone");
        app.wait_for("text:1 of 2 decided").expect("Undo came back");
    }

    #[test]
    fn digests_stay_one_line() {
        assert_eq!(digest("First line.\nSecond line.", 72), "First line.");
        assert_eq!(digest("  padded  ", 72), "padded");
        let long = "x".repeat(100);
        let cut = digest(&long, 10);
        assert_eq!(cut.chars().count(), 10);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn hunk_lines_keep_every_line() {
        assert!(hunk_lines("").is_empty());
        assert_eq!(hunk_lines("one\ntwo").len(), 2);
        // Nothing is cut: the docked hunk scrolls instead (finding 4).
        let many = (0..20)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        let lines = hunk_lines(&many);
        assert_eq!(lines.len(), 20);
        assert_eq!(lines.last().unwrap().as_str(), "19");
    }

    /// A surface with a synthetic proposal: the field alone, as `app.rs`
    /// mounts it through the shell.
    #[component]
    fn ProposalProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        field(state, Language::English)
    }

    #[test]
    fn the_keys_decide_the_docked_hunk_and_advance() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ProposalProbe>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the field");
        app.wait_for("id:revision-field").expect("the field");
        app.wait_for("text:Accept").expect("the docked proposal");

        assert!(app.shows("0 of 2 decided"));
        assert!(app.shows("compiles but"), "the old text is on screen");
        assert!(app.shows("compiles, but"), "the new text is on screen");
        assert!(app.shows("Tighten the promise."));

        // The docked proposal ignites (90ms); let the heat settle before the
        // colours are read.
        app.next_frame(Duration::from_millis(250))
            .expect("the ignition");
        // The old text is the palette's cold strike, the new text the same
        // appearance's hot proposal — drawn from `tokens`, not invented here.
        let strike = app
            .screen()
            .span_style("text:compiles but")
            .expect("the old text's span");
        let added = app
            .screen()
            .span_style("text:compiles, but")
            .expect("the new text's span");
        assert!(strike.decoration.line_through, "struck: {strike:?}");
        assert!(strike.decoration.underline, "and underlined: {strike:?}");
        assert_eq!(
            strike.decoration_color,
            Some(strike.color),
            "the strike and its underline are the cold colour"
        );
        let dark = strike.color == tokens::DARK.removed;
        assert!(
            dark || strike.color == tokens::LIGHT.removed,
            "the cold strike is the palette's removed: {:?}",
            strike.color
        );
        assert_eq!(
            added.color,
            if dark {
                tokens::DARK.added
            } else {
                tokens::LIGHT.added
            },
            "the proposal's colour is the same appearance's added one (the \
             settling heat is bound over it, which a resolved span does not \
             show)"
        );
        // While hunks wait to be judged, `Accept` is the field's one next
        // action and `Done` stays quiet (finding 7).
        let done = app
            .screen()
            .span_style("text:Done")
            .expect("the Done label");
        assert_eq!(
            done.color,
            if dark {
                tokens::DARK.ink_rest
            } else {
                tokens::LIGHT.ink_rest
            },
            "Done is the quiet action while hunks wait"
        );

        app.press_key("a").expect("press A");
        app.wait_for("text:1 of 2 decided")
            .expect("the decision is recorded");
        // The decided hunk stays in the reading position until its ignition
        // extinguishes; then the next undecided one comes forward.
        app.wait_for("text:no check")
            .expect("the next undecided hunk is docked");
        assert!(
            !app.shows("compiles but"),
            "the decided hunk left the reading position"
        );
        assert!(
            app.shows("1 not applied"),
            "the undecided hunk is counted: {:?}",
            app.screen().texts()
        );

        // The docked position advances only after the extinguish, which the
        // pumps above let pass.
        app.press_key("r").expect("press R");
        app.wait_for("text:2 of 2 decided").expect("both decided");
        // Nothing is left to judge: the last decided hunk stays docked with
        // its decision, so a re-decision (or `Undo`) happens on screen.
        assert!(
            app.shows("no check") && app.shows("Rejected"),
            "the decided hunk stays docked: {:?}",
            app.screen().texts()
        );
        assert!(
            app.screen()
                .matches("id:revision-accept")
                .expect("the selector"),
            "it can be decided again: {:?}",
            app.screen().texts()
        );
        // Every hunk judged: `Done` becomes the field's one next action.
        let done = app
            .screen()
            .span_style("text:Done")
            .expect("the Done label");
        assert_eq!(
            done.color,
            if dark {
                tokens::DARK.ink
            } else {
                tokens::LIGHT.ink
            },
            "Done is the primary action once every hunk is decided"
        );

        app.press_key("ctrl+z").expect("undo");
        app.wait_for("text:1 of 2 decided")
            .expect("the decision is back");
        assert!(
            app.screen()
                .matches("id:revision-accept")
                .expect("the selector"),
            "the docked proposal is back: {:?}",
            app.screen().texts()
        );

        // A row is a control: pressing it moves the reading position there,
        // so the mouse can reach every hunk.
        app.press("label:Revision hunk 1").expect("press the row");
        app.wait_for("text:compiles but")
            .expect("the first hunk docks on the mouse press");

        // `Done` is reachable without the mouse: the key runs it, keeping
        // the accepted change and discarding the one still undecided.
        app.press_key("ctrl+enter").expect("press Ctrl+Enter");
        app.wait_for("text:/^Approved changes applied to the document/")
            .expect("Done ran from the keyboard");
        app.wait_for("text:1 not applied")
            .expect("the undecided hunk was discarded, not written");
    }

    /// The field with the status line beside it, for `Copy`'s feedback.
    #[component]
    fn CopyStatusProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        let status_state = state.clone();
        view()
            .flex_col()
            .child(text(move || status_state.status.get().text.clone()).test_id("status-line"))
            .child(field(state, Language::English))
    }

    #[test]
    fn copy_reports_its_status() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            CopyStatusProbe,
        >()))
        .expect("start the probe");
        app.wait_for("id:revision-copy").expect("the copy action");
        app.press("id:revision-copy").expect("press Copy");
        app.wait_for("text:Approved result copied to the clipboard.")
            .expect("Copy reports its status");
    }

    /// A surface with nothing to decide: a Revision in flight, no hunks.
    #[component]
    fn BusyEscapeProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        let tab = state.active_tab().expect("the tab");
        state.arm_request_for_test(crate::state::RequestKind::Revision, tab.id);
        let open_state = state.clone();
        view()
            .child(when(
                move || open_state.revision_field_open(),
                move || field(state.clone(), Language::English),
            ))
            .child(text("probe-tail"))
    }

    #[test]
    fn escape_cancels_a_busy_revision_and_its_row_shows_the_hint() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            BusyEscapeProbe,
        >()))
        .expect("start");
        app.wait_for("id:revision-busy").expect("the busy row");
        assert!(app.shows("Esc"), "the busy row carries the Esc hint");
        app.press_key("escape").expect("press Esc");
        app.wait_for_gone("id:revision-field", Duration::from_secs(2))
            .expect("the cancelled revision left the field");
        app.wait_for("text:probe-tail").expect("the probe's tail");
    }

    /// Two documents, one Revision out on the first: the busy row follows its
    /// owner, and Escape on an idle tab never cancels the owner's request.
    #[component]
    fn RevisionBusyProjectionProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        let first = state.active.get().expect("A");
        open_probe_document(&state, PROBE_TEXT);
        let second = state.active.get().expect("B");
        state.set_active(first);
        state.arm_request_for_test(crate::state::RequestKind::Revision, first);
        let open_b = state.clone();
        let open_a = state.clone();
        let open_state = state.clone();
        view()
            .flex_col()
            .w(px(760.0))
            .h(px(720.0))
            .child(
                view()
                    .test_id("probe-open-b")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| open_b.set_active(second))
                    .child(prims::rest("Open B")),
            )
            .child(
                view()
                    .test_id("probe-open-a")
                    .focusable(false)
                    .on_press(move |_: &PressEvent| open_a.set_active(first))
                    .child(prims::rest("Open A")),
            )
            .child(when(
                move || open_state.revision_field_open(),
                move || field(state.clone(), Language::English),
            ))
    }

    #[test]
    fn a_busy_revision_shows_only_on_the_tab_that_owns_it() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            RevisionBusyProjectionProbe,
        >()))
        .expect("start the probe");
        app.wait_for("id:revision-busy").expect("A's busy row");
        app.press("id:probe-open-b").expect("switch to B");
        app.wait_for_gone("id:revision-busy", Duration::from_secs(2))
            .expect("B never shows A's busy row");
        app.press_key("escape").expect("Esc on the idle tab");
        app.press("id:probe-open-a").expect("back to A");
        app.wait_for("id:revision-busy")
            .expect("A's row is back, its request untouched by B's Esc");
        app.press_key("escape").expect("Esc on the owning tab");
        app.wait_for_gone("id:revision-busy", Duration::from_secs(2))
            .expect("the owning tab's Esc cancels its own row");
    }

    /// A surface that routes on `is_open`, as the shell does.
    #[component]
    fn OutcomeProbe() -> impl IntoElement {
        let state = AppState::new();
        state.revision_status.set(Some(failure_text()));
        let show_state = state.clone();
        let fail_state = state.clone();
        view()
            .child(when(
                move || show_state.revision_field_open(),
                move || field(state.clone(), Language::English),
            ))
            .child(
                text("fail-again")
                    .on_press(move || fail_state.revision_status.set(Some(failure_text()))),
            )
            .child(text("probe-tail"))
    }

    fn failure_text() -> SharedString {
        SharedString::from("Revision failed: Timed out after 60 s")
    }

    /// A field that stays mounted while a second proposal arrives in place —
    /// the case where nothing may inherit the first proposal's decisions.
    #[component]
    fn SwapProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        let swap_state = state.clone();
        view()
            .child(text("swap").on_press(move || {
                // A second proposal, read from the text as it is now (the
                // first proposal's accepted change included).
                let current = swap_state
                    .active_tab()
                    .expect("the probe document")
                    .text
                    .get()
                    .to_string();
                present(&swap_state, &current, REPLACEMENT_CHANGES);
            }))
            .child(field(state, Language::English))
    }

    /// A proposed line that would run as script in a web view.
    const SCRIPT_LINE: &str = "<script>alert('proposal')</script>";

    /// A proposal whose hunk is taller than the docked position shows at
    /// once, its last proposed line markup that would run as script.
    #[component]
    fn TallHunkProbe() -> impl IntoElement {
        let state = AppState::new();
        let (before, after) = tall_sides();
        let after = format!("{after}\n{SCRIPT_LINE}");
        let source = format!("{before}\n");
        open_probe_document(&state, &source);
        present(&state, &source, &[("Rewrite the block.", &before, &after)]);
        field(state, Language::English)
    }

    /// A proposal with more rows than the field can hold.
    #[component]
    fn ManyHunksProbe() -> impl IntoElement {
        let state = AppState::new();
        let (source, changes) = many_changes();
        open_probe_document(&state, &source);
        let changes: Vec<(&str, &str, &str)> = changes
            .iter()
            .map(|(reason, before, after)| (reason.as_str(), before.as_str(), after.as_str()))
            .collect();
        present(&state, &source, &changes);
        field(state, Language::English)
    }

    /// The whole room, with a synthetic proposal: the field box as `app.rs`
    /// mounts it.
    #[component]
    fn ShellProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        crate::ui::shell(state, Language::English, crate::ui::tokens::Layout::Wide)
    }

    #[component]
    fn DismissFocusProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        let text_state = state.clone();
        view()
            .flex_col()
            .h(relative(1.0))
            .child(
                text(move || {
                    if text_state
                        .active_tab()
                        .is_some_and(|tab| tab.text.get().contains('q'))
                    {
                        "typed"
                    } else {
                        "untouched"
                    }
                })
                .test_id("dismiss-editor-state"),
            )
            .child(crate::ui::shell(
                state,
                Language::English,
                crate::ui::tokens::Layout::Wide,
            ))
    }

    #[test]
    fn the_docked_proposal_sits_near_the_fields_middle_with_the_rows_around_it() {
        let mut app =
            Headless::start(EngineConfig::new(nsh_testing::windowed_root::<ShellProbe>()))
                .expect("start the room");
        app.set_viewport(Size {
            width: Points(1440.0),
            height: Points(900.0),
        })
        .expect("a 1440x900 window");
        app.first_render().expect("first render");
        app.wait_for("id:revision-proposal")
            .expect("the docked proposal");

        let nodes = app.screen().layout_nodes();
        let bounds = |test_id: &str| {
            nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(test_id))
                .map(|node| node.bounds)
                .unwrap_or_else(|| panic!("no {test_id} on screen: {:?}", app.screen().texts()))
        };
        let field = bounds("revision-field");
        let proposal = bounds("revision-proposal");
        let rows = bounds("revision-rows");
        let decisions = bounds("revision-decisions");
        let keys = bounds("revision-keys");

        let status_height = tokens::SPACE_3 + tokens::TYPE_UI_LINE;
        let expected = 900.0 - tokens::TITLE_ROW_H - status_height;
        assert!(
            (field.size.height.0 - expected).abs() < 2.0,
            "field height {} instead of {expected}",
            field.size.height.0
        );
        assert!(
            field.size.width.0 <= tokens::FIELD_READING_MAX_W + 1.0,
            "field width {}",
            field.size.width.0
        );

        // The docked proposal is at the field's vertical centre, and the
        // other hunk, the pips and the key hints are ordered around it.
        let middle = |b: &Bounds<Points>| b.origin.y.0 + b.size.height.0 / 2.0;
        assert!(
            (middle(&proposal) - middle(&field)).abs() < 80.0,
            "docked at {} of the field's {}",
            middle(&proposal),
            middle(&field)
        );
        assert!(rows.origin.y.0 <= proposal.origin.y.0);
        assert!(
            decisions.origin.y.0 > proposal.origin.y.0,
            "the pips and Done are under the docked proposal"
        );
        assert!(keys.origin.y.0 > decisions.origin.y.0);
        assert!(
            decisions.origin.y.0 + decisions.size.height.0
                <= field.origin.y.0 + field.size.height.0
        );
    }

    #[test]
    fn dismissing_done_returns_keyboard_focus_to_the_editor() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<DismissFocusProbe>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the shell");
        app.set_viewport(Size {
            width: Points(1440.0),
            height: Points(900.0),
        })
        .expect("a 1440x900 window");
        app.first_render().expect("first render");
        app.wait_for("id:revision-accept")
            .expect("the first hunk is on screen");

        app.press("id:revision-accept")
            .expect("accept the first hunk");
        app.wait_for("text:1 of 2 decided")
            .expect("the first decision");
        app.next_frame(Duration::from_millis(
            crate::ui::motion::EXTINGUISH_MS as u64 + 20,
        ))
        .expect("the next hunk docks");
        app.press("id:revision-accept")
            .expect("accept the second hunk");
        app.wait_for("text:2 of 2 decided")
            .expect("both hunk decisions");
        app.press("id:revision-done").expect("finish the proposal");
        app.wait_for("id:revision-dismiss")
            .expect("the Done outcome has a dismiss action");
        app.press("id:revision-dismiss")
            .expect("dismiss the outcome");

        app.press_key("q").expect("type into the focused editor");
        app.wait_for("text:typed")
            .expect("the source buffer receives the character");
    }

    #[test]
    fn a_dismissed_outcome_never_hides_the_next_one() {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<OutcomeProbe>(),
        ))
        .expect("start");
        app.wait_for("text:Revision failed: Timed out after 60 s")
            .expect("the failure is on screen");
        app.wait_for("id:revision-dismiss").expect("a way out");
        app.press("id:revision-dismiss").expect("dismiss");
        app.wait_for("text:probe-tail").expect("the probe's tail");
        assert!(
            !app.shows("Revision failed: Timed out after 60 s"),
            "the dismissed outcome hides the field"
        );

        // A second attempt failing the very same way writes the same outcome
        // without ever going back to nothing (what `Prepare revision` does):
        // a failure is never silently hidden behind the dismissal.
        app.press("text:fail-again").expect("it fails the same way");
        app.wait_for("text:Revision failed: Timed out after 60 s")
            .expect("the same failure shows again");
        assert!(
            app.screen()
                .matches("id:revision-dismiss")
                .expect("the selector"),
            "and can be dismissed again: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn done_key_stays_unbound_where_nothing_applies() {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<OutcomeProbe>(),
        ))
        .expect("start");
        app.wait_for("text:Revision failed: Timed out after 60 s")
            .expect("the failure is on screen");
        // `Ctrl+Enter` is `Done` only while a proposal could apply: with none
        // it belongs to the title row's `mod+enter` (`Review`), and the field
        // must not write `Done`'s own refusal over the outcome on screen.
        app.press_key("ctrl+enter").expect("press Ctrl+Enter");
        app.wait_for("text:probe-tail").expect("the probe's tail");
        assert!(
            app.shows("Revision failed: Timed out after 60 s"),
            "the outcome is untouched: {:?}",
            app.screen().texts()
        );
        assert!(
            !app.shows(crate::state::flow_copy::S::RevisionUnavailable.text(Language::English)),
            "and `Done` did not claim the key: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn a_second_proposal_starts_the_decisions_over() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<SwapProbe>()))
            .expect("start the field");
        app.wait_for("id:revision-field").expect("the field");
        app.press_key("a").expect("press A");
        app.wait_for("text:1 of 2 decided").expect("one decided");
        // The decided row appears once the dock has extinguished (a timer),
        // so it is waited for rather than read in the same frame.
        app.wait_for("text:Tighten the promise. · Accepted")
            .expect("the accepted hunk's row");

        // The proposal is replaced in place: same ordinals, same change ids,
        // other content. Nothing of the first proposal's decisions may stick.
        app.press("text:swap").expect("a second proposal");
        app.wait_for("text:0 of 2 decided")
            .expect("the decisions started over");
        assert!(
            app.shows("compiles cleanly") && app.shows("Another take."),
            "the second proposal's docked hunk: {:?}",
            app.screen().texts()
        );
        assert!(
            !app.shows("· Accepted") && !app.shows("· Rejected"),
            "nothing is shown as decided: {:?}",
            app.screen().texts()
        );
        assert!(
            app.screen()
                .matches("id:revision-accept")
                .expect("the selector"),
            "and its hunk can be accepted: {:?}",
            app.screen().texts()
        );
    }

    #[test]
    fn a_tall_hunk_shows_every_line() {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<TallHunkProbe>(),
        ))
        .expect("start the field");
        app.wait_for("id:revision-proposal-text")
            .expect("the docked text region");
        // Nothing is cut out of an Accept: the whole side is on screen (the
        // region scrolls).
        for line in ["old line 1", "old line 20", "new line 1", "new line 20"] {
            assert!(
                app.shows(line),
                "{line} is on screen: {:?}",
                app.screen().texts()
            );
        }
    }

    #[test]
    fn a_huge_proposal_keeps_the_decision_row_in_the_field() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ManyHunksProbe,
        >()))
        .expect("start the field");
        app.set_viewport(Size {
            width: Points(1440.0),
            height: Points(900.0),
        })
        .expect("a 1440x900 window");
        app.first_render().expect("first render");
        app.wait_for("id:revision-decisions")
            .expect("the decision row");

        let nodes = app.screen().layout_nodes();
        let bounds = |test_id: &str| {
            nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(test_id))
                .map(|node| node.bounds)
                .unwrap_or_else(|| panic!("no {test_id} on screen"))
        };
        let field = bounds("revision-field");
        let decisions = bounds("revision-decisions");
        let keys = bounds("revision-keys");
        let rows = bounds("revision-rows");
        assert!(
            rows.size.height.0 > 0.0,
            "the rows get the room left: {:?}",
            rows.size
        );
        assert!(
            decisions.origin.y.0 >= field.origin.y.0
                && decisions.origin.y.0 + decisions.size.height.0
                    <= field.origin.y.0 + field.size.height.0,
            "the pips and Done stay inside the field: {decisions:?} in {field:?}"
        );
        assert!(
            keys.origin.y.0 + keys.size.height.0 <= field.origin.y.0 + field.size.height.0,
            "and so do the key hints: {keys:?}"
        );

        // The reading position reaches the end of a huge proposal: `J` walks
        // there, and the docked hunk comes into view inside the rows' own
        // scroll view.
        for _ in 0..39 {
            app.press_key("j").expect("press J");
        }
        app.wait_for("text:Reason 39.")
            .expect("the last hunk docks");
        let nodes = app.screen().layout_nodes();
        let bounds = |test_id: &str| {
            nodes
                .iter()
                .find(|node| node.test_id.as_deref() == Some(test_id))
                .map(|node| node.bounds)
                .unwrap_or_else(|| panic!("no {test_id} on screen"))
        };
        let rows = bounds("revision-rows");
        let docked = bounds("revision-proposal");
        assert!(
            docked.origin.y.0 >= rows.origin.y.0
                && docked.origin.y.0 + docked.size.height.0 <= rows.origin.y.0 + rows.size.height.0,
            "the docked hunk is kept in view: {docked:?} in {rows:?}"
        );
    }

    /// `J`/`K` stepping is in the "stays instant" list: the docked hunk takes
    /// the reading position in the press's own frame, the scroll it asks for is
    /// not animated (nsh would otherwise trail it over `300 ms`), and nothing
    /// about the view moves afterwards.
    #[test]
    fn stepping_a_hunk_puts_the_dock_in_the_reading_position_at_once() {
        use std::sync::{Arc, Mutex};

        use nsh_core::{
            Command, EventKind, EventPayload, MountItem, NodeId, PayloadValue, ROOT_ID,
            keymap::Keystroke, platform::Os,
        };

        let mut config = EngineConfig::new(nsh_testing::windowed_root::<ManyHunksProbe>());
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the field");
        let keymap = Arc::new(Mutex::new(None));
        // Every scroll the field asks for, by the view it moves.
        let scrolls = Arc::new(Mutex::new(Vec::<(NodeId, bool)>::new()));
        app.observe({
            let keymap = keymap.clone();
            let scrolls = scrolls.clone();
            move |_, batch| {
                for item in &batch.items {
                    match item {
                        MountItem::Keymap(mounted) => {
                            *keymap.lock().expect("keymap record") = Some(mounted.clone());
                        }
                        MountItem::Command {
                            id,
                            command: Command::ScrollTo { animated, .. },
                        } => scrolls
                            .lock()
                            .expect("scroll record")
                            .push((*id, *animated)),
                        _ => {}
                    }
                }
            }
        });
        app.set_viewport(Size {
            width: Points(1440.0),
            height: Points(900.0),
        })
        .expect("a 1440x900 window");
        app.first_render().expect("first render");
        app.wait_for("id:revision-decisions")
            .expect("the decision row");
        let rows = app
            .screen()
            .layout_nodes()
            .into_iter()
            .find(|node| node.test_id.as_deref() == Some("revision-rows"))
            .expect("the rows' scroll view")
            .id;
        scrolls.lock().expect("scroll record").clear();
        for _ in 0..12 {
            app.press_key("j").expect("press J");
        }

        // The dock sits at the reading position once the scroll has landed.
        let off_center = |screen: &nsh_testing::Screen| {
            let node = |test_id: &str| {
                screen
                    .layout_nodes()
                    .into_iter()
                    .find(|node| node.test_id.as_deref() == Some(test_id))
                    .unwrap_or_else(|| panic!("no {test_id} on screen"))
                    .bounds
            };
            let middle =
                |bounds: nsh_core::Bounds<Points>| bounds.origin.y.0 + bounds.size.height.0 / 2.0;
            (middle(node("revision-proposal")) - middle(node("revision-rows"))).abs()
        };

        // Dispatch J as the mounted keymap does and apply the batch, without
        // letting a frame run.
        let stroke = Keystroke::parse("j", Os::Windows).expect("the J keystroke");
        let command = keymap
            .lock()
            .expect("keymap record")
            .as_ref()
            .expect("the mounted keymap")
            .bindings()
            .iter()
            .rev()
            .find(|binding| binding.keystroke == stroke)
            .expect("the J binding")
            .id;
        let engine = app.engine().control();
        engine.dispatch_event(
            ROOT_ID,
            EventKind::KeyCommand,
            EventPayload::Value(PayloadValue::Number(f64::from(command))),
        );
        let (sent, received) = std::sync::mpsc::channel();
        engine.flush(move |_| {
            let _ = sent.send(());
        });
        received
            .recv_timeout(Duration::from_secs(5))
            .expect("apply the press");
        app.catch_up();
        // Only the docked hunk shows its new text.
        assert!(
            app.shows("new 13") && !app.shows("new 12"),
            "the press docked the next hunk: {:?}",
            app.screen().texts()
        );
        let stepped = off_center(app.screen());
        assert!(
            stepped <= 1.0,
            "the docked hunk is centred in the press's own frame: {stepped:.2} points off"
        );
        let issued: Vec<bool> = scrolls
            .lock()
            .expect("scroll record")
            .iter()
            .filter(|(id, _)| *id == rows)
            .map(|(_, animated)| *animated)
            .collect();
        assert!(
            !issued.is_empty() && issued.iter().all(|animated| !animated),
            "the rows' scroll is asked for unanimated: {issued:?}"
        );
        app.settle();
        assert_eq!(
            off_center(app.screen()),
            stepped,
            "the rows do not move after the press frame"
        );
    }

    #[component]
    fn ColumnMarksProbe() -> impl IntoElement {
        let state = AppState::new();
        open_probe_document(&state, PROBE_TEXT);
        present(&state, PROBE_TEXT, TWO_CHANGES);
        let marks_state = state.clone();
        let edit_state = state.clone();
        let other_state = state.clone();
        view()
            .child(text(move || {
                marks_state.active_tab().map_or_else(
                    || "marks: no tab".to_owned(),
                    |tab| describe_marks(&column_decorations(&marks_state, &tab)),
                )
            }))
            .child(text("edit-first").on_press(move || {
                if let Some(tab) = edit_state.active_tab() {
                    let edited = tab.text.get().replacen("compiles but", "compiles, yet", 1);
                    tab.text.set(SharedString::from(edited));
                    tab.revision.update(|revision| *revision += 1);
                    edit_state.note_edit(tab.id);
                }
            }))
            .child(text("other-document").on_press(move || other_state.new_document()))
            .child(field(state, Language::English))
    }

    /// The marks as `line:column-line:column` ranges, each flagged when its
    /// style is anything but the cold strike: a 1px strike and underline in
    /// the palette's removed colour, the glyphs left alone, nothing on the
    /// line or in the gutter.
    fn describe_marks(decorations: &[EditorDecoration]) -> String {
        use nsh_core::StyleDecl;
        let cold = [
            StyleDecl::Set(
                StyleKey::TextDecorationLine,
                PropertyValue::TextDecoration(Some(TextDecoration {
                    underline: true,
                    line_through: true,
                })),
            ),
            StyleDecl::Set(
                StyleKey::TextDecorationColor,
                PropertyValue::Color(Some(tokens::palette().removed)),
            ),
            StyleDecl::Set(
                StyleKey::TextDecorationThickness,
                PropertyValue::OptPoints(Some(px(1.0))),
            ),
        ];
        let marks: Vec<String> = decorations
            .iter()
            .map(|decoration| {
                let struck_cold = decoration
                    .style
                    .as_ref()
                    .is_some_and(|style| style.decls() == &cold[..])
                    && decoration.line_style.is_none()
                    && decoration.gutter.is_none()
                    && decoration.class.is_none();
                let range = decoration.range;
                format!(
                    "{}:{}-{}:{}{}",
                    range.start.line,
                    range.start.column,
                    range.end.line,
                    range.end.column,
                    if struck_cold { "" } else { " (not cold)" }
                )
            })
            .collect();
        if marks.is_empty() {
            "marks: none".to_owned()
        } else {
            format!("marks: {}", marks.join(" "))
        }
    }

    #[test]
    fn the_column_strikes_the_undecided_hunks_old_words_cold() {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            ColumnMarksProbe,
        >()))
        .expect("start the probe");
        // `compiles but no check`: both hunks wait, both old texts struck.
        app.wait_for("text:marks: 0:0-0:12 0:13-0:21")
            .expect("each undecided hunk's old words are struck cold");

        // Accept: the replacement is plain text, its strike gone in the same
        // step; the other hunk's mark follows its bytes one column on.
        app.press_key("a").expect("accept the first hunk");
        app.wait_for("text:marks: 0:14-0:22")
            .expect("the accepted hunk loses its mark, the other one moves");
        app.wait_for("text:Tighten the promise. · Accepted")
            .expect("the second hunk is docked");

        // Reject: the cold marks go.
        app.press_key("r").expect("reject the second hunk");
        app.wait_for("text:marks: none")
            .expect("a rejected hunk loses its marks");

        // Undo walks back: undecided again, struck again.
        app.press_key("ctrl+z").expect("undo the rejection");
        app.wait_for("text:marks: 0:14-0:22")
            .expect("the undecided hunk is struck again");
        app.press_key("ctrl+z").expect("undo the accept");
        app.wait_for("text:marks: 0:0-0:12 0:13-0:21")
            .expect("the reviewed words are back, and struck");

        app.press("text:edit-first")
            .expect("edit inside the first hunk");
        app.wait_for("text:marks: 0:14-0:22")
            .expect("only the untouched hunk is marked, where it moved");

        // Another document on screen: the proposal's marks stay in its own.
        app.press("text:other-document")
            .expect("open another document");
        app.wait_for("text:marks: none")
            .expect("another document carries no marks");
    }

    #[test]
    fn the_docked_proposal_reads_as_a_labelled_group_of_lines() {
        let mut app = Headless::start(EngineConfig::new(
            nsh_testing::windowed_root::<TallHunkProbe>(),
        ))
        .expect("start the field");
        app.wait_for("id:revision-proposal-after")
            .expect("the proposal's lines");
        let screen = app.screen();
        assert_eq!(
            screen.count("label:Proposed text").expect("the selector"),
            1,
            "one labelled proposal: {:?}",
            screen.texts()
        );
        // Every proposed line is a text inside the labelled group, in the
        // group the harness reads by its id.
        for group in ["label:Proposed text", "id:revision-proposal-after"] {
            assert_eq!(
                screen
                    .count(&format!("{group} >> text:/^new line [0-9]+$/"))
                    .expect("the selector"),
                20,
                "every proposed line is a text of {group}: {:?}",
                screen.texts()
            );
            assert!(
                !screen
                    .matches(&format!("{group} >> text:old line 1"))
                    .expect("the selector"),
                "the old text is not part of the proposal"
            );
        }
        // Proposed markup is inert: its script is a line of text in the
        // proposal, and nothing in the field renders it as a page.
        assert_eq!(
            screen
                .count(&format!("id:revision-proposal-after >> text:{SCRIPT_LINE}"))
                .expect("the selector"),
            1,
            "the script reads as text: {:?}",
            screen.texts()
        );
        assert!(
            screen
                .layout_nodes()
                .iter()
                .all(|node| node.kind != nsh_core::ViewKind::WebView),
            "the field holds no web view"
        );
    }

    /// The file the save-conflict probe opens.
    static CONFLICT_DOCUMENT: std::sync::Mutex<Option<std::path::PathBuf>> =
        std::sync::Mutex::new(None);

    /// The source on disk the save-conflict probe opens.
    const CONFLICT_SOURCE: &str = "Original\nUnchanged\n";

    /// The field over a document opened from disk, with the title row's Save
    /// and the banner the column shows when a save is refused. The proposal
    /// arrives on `propose`, once the file has loaded; no Review runs.
    #[component]
    fn SaveConflictProbe() -> impl IntoElement {
        let path = CONFLICT_DOCUMENT
            .lock()
            .expect("the document path")
            .clone()
            .expect("the test set the document path");
        let state = AppState::with_vault(mt_core::credentials::CredentialVault::with_test_store(
            std::sync::Arc::new(crate::test_vault::NoStore),
        ));
        state.open_file(path);
        let propose_state = state.clone();
        let save_state = state.clone();
        let conflict_state = state.clone();
        let banner_state = state.clone();
        let tabs = state.tabs;
        view()
            .child(text("propose").on_press(move || {
                present(
                    &propose_state,
                    CONFLICT_SOURCE,
                    &[("Revise the word.", "Original", "Revised")],
                );
            }))
            .child(text("save").on_press(move || save_state.save_active()))
            .child(when(
                move || crate::ui::notices::has_conflict(&conflict_state),
                move || {
                    crate::ui::notices::conflict_banner(
                        banner_state.clone(),
                        Language::English,
                        |_| {},
                    )
                },
            ))
            .child(text(move || {
                let tabs = tabs.get();
                let tab = tabs.first();
                format!(
                    "Buffer: {:?} dirty={}",
                    tab.map(|tab| tab.text.get().to_string())
                        .unwrap_or_default(),
                    tab.is_some_and(|tab| tab.dirty.get())
                )
            }))
            .child(field(state, Language::English))
    }

    /// An accepted change, applied with `Done`, saves through the same
    /// conflict check as any edit: after another writer changes the file,
    /// Save is refused with the conflict banner and the disk keeps the other
    /// writer's bytes; the accepted text stays in the buffer, unsaved.
    #[test]
    fn an_applied_change_does_not_overwrite_a_file_changed_on_disk() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("plan.md");
        std::fs::write(&path, CONFLICT_SOURCE).expect("the file on disk");
        *CONFLICT_DOCUMENT.lock().expect("the document path") = Some(path.clone());

        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
            SaveConflictProbe,
        >()))
        .expect("start the probe");
        let opened = format!("Buffer: {CONFLICT_SOURCE:?} dirty=false");
        app.wait_for(&format!("text:{opened}"))
            .expect("the file is open");
        app.press("text:propose").expect("present the proposal");
        app.wait_for("id:revision-field").expect("the field");
        app.press_key("a").expect("accept the hunk");
        let applied = format!("Buffer: {:?} dirty=true", "Revised\nUnchanged\n");
        app.wait_for(&format!("text:{applied}"))
            .expect("the accepted hunk is in the buffer");
        app.press_key("ctrl+enter").expect("press Ctrl+Enter");
        app.wait_for("text:/^Approved changes applied to the document/")
            .expect("Done ran");
        assert_eq!(
            app.screen()
                .count("id:conflict-banner")
                .expect("the selector"),
            0,
            "no conflict before the other writer"
        );

        let external = "Changed elsewhere, at another length.\n";
        std::fs::write(&path, external).expect("the other writer's change");
        app.press("text:save").expect("save");
        app.wait_for("id:conflict-banner")
            .expect("the save is refused as a conflict");
        assert_eq!(
            std::fs::read_to_string(&path).expect("read the file"),
            external,
            "a refused save leaves the disk alone"
        );
        assert!(
            app.shows(&applied),
            "the accepted text stays, unsaved: {:?}",
            app.screen().texts()
        );
    }

    /// One untitled document holding `text`, the source a probe's proposal
    /// is read from.
    fn open_probe_document(state: &AppState, text: &str) {
        state.new_document();
        if let Some(tab) = state.active_tab() {
            tab.text.set(SharedString::from(text.to_owned()));
        }
    }
}
