//! Full-screen reading chrome: the quiet exit control over the reading
//! surface. All layout hiding is driven by `AppState::fullscreen_reading`.

use std::cell::Cell;

use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::{
    state::AppState,
    ui::{
        motion, prims,
        tokens::{self, FONT_UI, SPACE_1, SPACE_2, SPACE_3, TYPE_UI, TYPE_UI_LINE},
    },
};

pub(crate) fn exit_control(state: AppState, language: Language) -> impl IntoElement {
    let hovered = signal(false);
    let focused = signal(false);
    let opacity = animated_value(0.0);
    let before = Cell::new(None);
    effect(move || {
        let shown = hovered.get() || focused.get();
        let reduced = motion::reduced_motion();
        if before.replace(Some((shown, reduced))) == Some((shown, reduced)) {
            return;
        }
        let target = if shown { 1.0 } else { 0.0 };
        if reduced {
            opacity.set(target);
        } else {
            opacity.timing(target, motion::HOVER_MS, motion::EASE_OUT);
        }
    });
    let duration = prims::press_color_duration();
    let press_state = state;
    let label = match language {
        Language::English => "Exit full-screen reading",
        Language::Chinese => "退出全屏阅读",
    };
    let visible = match language {
        Language::English => "Exit",
        Language::Chinese => "退出",
    };
    prims::press_feedback_with_duration(
        view()
            .test_id("reading-exit")
            .role(AccessibilityRole::Button)
            .focusable(true)
            .optional_label(Some(SharedString::from(label)))
            .absolute()
            .top(px(SPACE_3))
            .right(px(SPACE_3))
            .z_index(6)
            .cursor_pointer()
            .flex_row()
            .items_center()
            .gap(px(SPACE_2))
            .px(px(SPACE_2))
            .py(px(SPACE_1))
            .bg(move || tokens::palette().room)
            .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
            .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
            .on_focus(move || focused.set(true))
            .on_blur(move || focused.set(false))
            .on_press(move |_: &PressEvent| {
                press_state.exit_fullscreen_reading();
            })
            .bind_opacity(&opacity),
        duration,
    )
    .child(motion::ease_out(
        text(visible)
            .font_family(FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(px(TYPE_UI_LINE))
            .text_color(move || tokens::palette().ink_rest),
    ))
}
