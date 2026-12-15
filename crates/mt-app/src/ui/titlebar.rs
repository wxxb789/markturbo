//! Contract: [`title_row`] owns the top row height, native caption clearance
//! (`prims::caption_insets()`), window drag region, file-name/view/review
//! controls, and the `Ctrl+Enter` / `Mod+E` / `Escape` row bindings.
//!
//! `Review` stays in the row, dimmed while unavailable.

use mt_core::settings::Language;
use nsh_core::{Color, element::KeyOptions, keymap::When, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, View as DocumentView, flow_copy},
    ui::{
        consent, motion, notices, prims, room,
        tokens::{
            self, COLUMN_GAP, HAIRLINE, RAIL_W, SPACE_1, SPACE_2, SPACE_3, TITLE_ROW_H, TYPE_UI,
            TYPE_UI_LINE,
        },
    },
};

#[cfg(test)]
use crate::ui::shell;

mod menu;

use menu::{MenuMotion, menu_anchor, menu_scrim};

pub fn title_row(state: AppState, language: Language) -> impl IntoElement {
    let fullscreen_state = state.clone();
    let review_state = state.clone();
    effect(move || bind_mod_enter(&review_state));
    let cycle_state = state.clone();
    on_key("mod+e", move |_: &str| cycle_view(&cycle_state));

    let menu = MenuMotion::new(state.title_menu_open);

    // Escape cancels an in-flight Translation unless consent or a higher layer owns it.
    let translation_state = state.clone();
    effect(move || {
        if !translation_state.translation_busy() || consent::is_open(&translation_state) {
            return;
        }
        let keys_state = translation_state.clone();
        on_key_with(
            "escape",
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_| {
                room::escape(&keys_state);
            },
        );
    });

    let escape_state = state.clone();
    on_key_with(
        "escape",
        KeyOptions {
            when: When::Always,
            pass_through: true,
            ..KeyOptions::default()
        },
        move |_: &str| {
            room::escape(&escape_state);
        },
    );

    view()
        .test_id("title-row")
        .style_when(
            move || fullscreen_state.fullscreen_reading.get(),
            |style| style.hidden(),
        )
        .relative()
        // Above the workspace/field so the menu panel paints over them; the
        // shell's overlay layer still sits above the whole room.
        .z_index(5)
        .h(move || Length::from(px(TITLE_ROW_H.max(prims::caption_insets().top.0))))
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(SPACE_3))
        .pl(move || {
            Length::from(px(
                (RAIL_W + COLUMN_GAP).max(prims::caption_insets().left.0 + SPACE_3)
            ))
        })
        .pr(move || Length::from(px(prims::caption_insets().right.0 + SPACE_3)))
        .bg(move || tokens::palette().room)
        .window_drag(true)
        .child(when(move || menu.is_open(), {
            let state = state.clone();
            move || menu_scrim(state.clone(), menu)
        }))
        .child(when(
            {
                let state = state.clone();
                move || state.active.get().is_some()
            },
            {
                let state = state.clone();
                move || file_name(state.clone(), language).into_element()
            },
        ))
        .child(view().flex_1())
        .child(view_button(state.clone(), language))
        .child(review_action(state.clone(), language))
        .child(menu_anchor(state, language, menu))
}

/// Binds `Ctrl+Enter` (`mod+enter`; plus `ctrl+enter` on Apple keyboards) to
/// [`mod_enter`]. Call inside an effect so bindings drop while a consent card
/// is open and owns raw `KeyDown`/`KeyUp` hold events.
pub fn bind_mod_enter(state: &AppState) {
    if consent::is_open(state) {
        return;
    }
    let keys: &[&str] = if apple_keys() {
        &["mod+enter", "ctrl+enter"]
    } else {
        &["mod+enter"]
    };
    for keystroke in keys {
        let state = state.clone();
        on_key_with(
            keystroke,
            KeyOptions {
                when: When::Always,
                ..KeyOptions::default()
            },
            move |_: &str| mod_enter(&state),
        );
    }
}

fn mod_enter(state: &AppState) {
    if consent::is_open(state) {
        return;
    }
    if state.revision_done_applies() {
        state.revision_done();
        return;
    }
    if state.active.get().is_some()
        && state.revision_hunks.get().is_empty()
        && !notices::guard_is_open(state)
        && !state.review_busy()
        && !state.reopen_review()
    {
        state.start_review();
    }
}

fn file_name(state: AppState, language: Language) -> impl IntoElement {
    let folder_state = state.clone();
    let name_state = state.clone();
    let label_state = state.clone();
    let dirty_state = state.clone();
    let press_state = state;
    // Shared timing keeps the plate, folder, and file name synchronized on theme switch.
    let duration = prims::press_color_duration();
    prims::press_feedback_with_duration(
        view()
            .test_id("title-file")
            .role(AccessibilityRole::Button)
            .optional_label(move || {
                label_state
                    .active_tab()
                    .map(|tab| SharedString::from(show_context_label(language, &tab.title)))
            })
            .window_drag(false)
            .cursor_pointer()
            .bg(Color::TRANSPARENT)
            .on_press(move || {
                press_state.toggle_context();
                press_state.focus_editor();
            }),
        duration,
    )
    .flex_row()
    .items_center()
    .gap(px(SPACE_2))
    .flex_shrink(1.0)
    .min_w(px(0.0))
    .group()
    .child(
        // Hover/focus ink must live directly on the text nodes since parent
        // color does not override an explicit child `text_color`.
        motion::ease_out(
            text(move || match folder_state.active_tab() {
                Some(tab) if !tab.untitled => tab
                    .path
                    .parent()
                    .and_then(|parent| parent.file_name())
                    .and_then(|name| name.to_str())
                    .map(|name| SharedString::from(format!("{name} /")))
                    .unwrap_or_default(),
                _ => SharedString::from(""),
            })
            .font_family(tokens::FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_caption)
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.text_color(|| tokens::palette().ink_rest))
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink_rest)),
        ),
    )
    .child(motion::ease_out(
        text(move || match name_state.active_tab() {
            Some(tab) => tab.title.clone(),
            None => SharedString::from(""),
        })
        .test_id("title-file-name")
        .font_family(tokens::FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(move || tokens::palette().ink_rest)
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .transition_colors()
        .duration(move || duration.get())
        .group_hover(|s| s.text_color(|| tokens::palette().ink).underline())
        .group_focus_visible(|s| s.text_color(|| tokens::palette().ink).underline())
        .truncate(),
    ))
    .child(when(
        move || dirty_state.active_tab().is_some_and(|tab| tab.dirty.get()),
        move || {
            text("\u{25CF}")
                .test_id("title-dirty")
                .font_family(tokens::FONT_UI)
                .text_size(px(TYPE_UI))
                .line_height(px(TYPE_UI_LINE))
                .text_color(move || tokens::palette().ink)
                .into_element()
        },
    ))
}

fn cycle_view(state: &AppState) {
    if consent::is_open(state) {
        return;
    }
    if state.fullscreen_reading.get_untracked() {
        // One step out of reading and into the text, with the live preview.
        state.edit_from_reading();
        return;
    }
    let from_preview = state.active_view() == DocumentView::Preview;
    state.cycle_view();
    if from_preview && let Some(tab) = state.active_tab() {
        state.hand_off_reading_line(tab.id);
    }
    state.focus_editor();
}

fn view_button(state: AppState, language: Language) -> View {
    let mode = computed({
        let state = state.clone();
        move || state.active_view()
    });
    let track = state.view_track;
    let active = state.active;
    let duration = prims::press_color_duration();
    prims::press_feedback_with_duration(
        view()
            .test_id("title-view")
            .role(AccessibilityRole::Button)
            .label(move || {
                let current = view_name(mode.get(), language);
                let next = view_name(mode.get().next(), language);
                SharedString::from(match language {
                    Language::English => format!("View: {current} — switch to {next}"),
                    Language::Chinese => format!("视图：{current} — 切换到{next}"),
                })
            })
            .window_drag(false)
            .cursor_pointer()
            .flex_row()
            .items_center()
            .gap(px(SPACE_2))
            .px(px(SPACE_2))
            .py(px(SPACE_1))
            .group()
            .border(px(HAIRLINE))
            .border_color(Color::TRANSPARENT)
            .focus_visible(|s| s.border_color(|| tokens::palette().ink))
            .disabled(move || active.get().is_none())
            .disabled_style(|s| s.opacity(0.45))
            .on_press(move || cycle_view(&state)),
        duration,
    )
    .child(view_glyph(track, duration))
    .child(motion::ease_out(
        prims::rest(move || view_name(mode.get(), language))
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.text_color(|| tokens::palette().ink))
            .group_focus_visible(|s| s.text_color(|| tokens::palette().ink)),
    ))
}

fn view_glyph(track: Signal<f32>, duration: Signal<f32>) -> View {
    let bounds = tokens::VIEW_GLYPH_W - 2.0 * HAIRLINE;
    motion::ease_out(
        view()
            .test_id("title-view-glyph")
            .relative()
            .w(px(tokens::VIEW_GLYPH_W))
            .h(px(tokens::VIEW_GLYPH_H))
            .border(px(HAIRLINE))
            .border_color(move || tokens::palette().ink_rest)
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| s.border_color(|| tokens::palette().ink))
            .group_focus_visible(|s| s.border_color(|| tokens::palette().ink)),
    )
    .overflow_hidden()
    .children([1.0, 2.0].into_iter().map(|segment| {
        view()
            .absolute()
            .left(px(bounds * segment / 3.0))
            .top(px(0.0))
            .bottom(px(0.0))
            .w(px(HAIRLINE))
            .bg(move || tokens::palette().hairline)
            .into_element()
    }))
    .child(
        view()
            .test_id("title-view-fill")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .bottom(px(0.0))
            .w(move || px(bounds * track.get()))
            .bg(move || tokens::palette().ink_at(0.24)),
    )
    .child(
        view()
            .test_id("title-view-needle")
            .absolute()
            .left(move || {
                px((bounds * track.get() - tokens::VIEW_NEEDLE_W / 2.0)
                    .clamp(0.0, bounds - tokens::VIEW_NEEDLE_W))
            })
            .top(px(0.0))
            .bottom(px(0.0))
            .w(px(tokens::VIEW_NEEDLE_W))
            .bg(move || tokens::palette().ink),
    )
}

fn view_name(view: DocumentView, language: Language) -> &'static str {
    match view {
        DocumentView::Edit => i18n::t(language, Key::ModeSource),
        DocumentView::Split => match language {
            Language::English => "Split",
            Language::Chinese => "分栏",
        },
        DocumentView::Preview => i18n::t(language, Key::ModeNative),
    }
}

fn review_action(state: AppState, language: Language) -> impl IntoElement {
    let enabled_state = state.clone();
    let blocked_state = state.clone();
    let enabled = move || {
        enabled_state.active.get().is_some()
            && enabled_state.revision_hunks.get().is_empty()
            && !enabled_state.review_start_waiting()
    };
    let press_enabled = enabled.clone();
    let waiting_state = state.clone();
    let hint_state = state.clone();
    let start = state;
    view()
        .flex_row()
        .items_center()
        .gap(px(SPACE_2))
        .child(
            row_action(
                "title-review",
                i18n::t(language, Key::Review),
                true,
                enabled,
                move || {
                    if press_enabled() && !start.reopen_review() {
                        // A newly opened consent card keeps focus; focus_editor
                        // restores focus only when Review did not open a modal.
                        start.start_review();
                        start.focus_editor();
                    }
                },
            )
            .optional_accessibility_description(move || {
                if waiting_state.review_start_waiting() {
                    Some(SharedString::from(
                        flow_copy::S::ReviewWaitingElsewhere.text(language),
                    ))
                } else if !blocked_state.revision_hunks.get().is_empty() {
                    Some(SharedString::from(review_blocked_label(language)))
                } else {
                    None
                }
            }),
        )
        .child(when(
            move || hint_state.review_start_waiting(),
            move || {
                view()
                    .test_id("title-review-wait")
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .child(
                        prims::faint(move || flow_copy::S::ReviewWaitingElsewhere.text(language))
                            .truncate(),
                    )
            },
        ))
}

fn row_action(
    test_id: &'static str,
    label: &'static str,
    strong: bool,
    enabled: impl Fn() -> bool + Clone + 'static,
    on_press: impl Fn() + 'static,
) -> View {
    let duration = prims::press_color_duration();
    let mut label_text = motion::ease_out(
        text(label)
            .font_family(if strong {
                tokens::FONT_MEDIUM
            } else {
                tokens::FONT_UI
            })
            .font_weight(if strong {
                tokens::WEIGHT_MEDIUM
            } else {
                tokens::WEIGHT_UI
            })
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || {
                if strong {
                    tokens::palette().ink
                } else {
                    tokens::palette().ink_rest
                }
            })
            .underline_offset(px(4.0))
            .transition_colors()
            .duration(move || duration.get())
            .group_hover(|s| {
                s.text_color(|| tokens::palette().ink)
                    .underline()
                    .text_decoration_color(|| tokens::palette().ink)
            })
            .group_focus_visible(|s| {
                s.text_color(|| tokens::palette().ink)
                    .underline()
                    .text_decoration_color(|| tokens::palette().ink)
            }),
    );
    if strong {
        label_text = label_text
            .underline()
            .text_decoration_color(move || tokens::palette().ink_at(0.34));
    }
    let press_enabled = enabled.clone();
    prims::press_feedback_with_duration(
        view()
            .test_id(test_id)
            .role(AccessibilityRole::Button)
            .optional_label(Some(SharedString::from(label)))
            .window_drag(false)
            .cursor_pointer()
            .bg(Color::TRANSPARENT)
            .rounded(px(0.0))
            .px(px(SPACE_1))
            .py(px(SPACE_1))
            .group()
            .disabled(move || !press_enabled())
            .disabled_style(|s| s.opacity(0.45))
            .on_press(on_press),
        duration,
    )
    .child(label_text)
}

fn show_context_label(language: Language, name: &str) -> String {
    match language {
        Language::English => format!("Show agent context for {name}"),
        Language::Chinese => format!("显示 {name} 的智能体上下文"),
    }
}

fn review_blocked_label(language: Language) -> &'static str {
    match language {
        Language::English => "Finish or close the current revision before running Review.",
        Language::Chinese => "请先完成或关闭当前修订，再运行审查。",
    }
}

#[cfg(test)]
mod tests;
