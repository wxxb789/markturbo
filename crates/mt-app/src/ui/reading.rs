//! Full-screen reading chrome: the quiet controls over the reading surface
//! that hand the document to the editor or close the reading view. All layout
//! hiding is driven by `AppState::fullscreen_reading`.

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

/// What one reading-chrome control asks for.
#[derive(Clone, Copy)]
enum ReadingAction {
    Edit,
    Exit,
}

impl ReadingAction {
    fn test_id(self) -> &'static str {
        match self {
            Self::Edit => "reading-edit",
            Self::Exit => "reading-exit",
        }
    }

    fn labels(self, language: Language) -> (&'static str, &'static str) {
        match (self, language) {
            (Self::Edit, Language::English) => ("Edit this document", "Edit"),
            (Self::Edit, Language::Chinese) => ("编辑此文档", "编辑"),
            (Self::Exit, Language::English) => ("Exit full-screen reading", "Exit"),
            (Self::Exit, Language::Chinese) => ("退出全屏阅读", "退出"),
        }
    }
}

/// The reading controls: edit in place, or leave reading. The exit control is
/// the last one, nearest the corner.
pub(crate) fn exit_control(state: AppState, language: Language) -> impl IntoElement {
    view()
        .absolute()
        .top(px(SPACE_3))
        .right(px(SPACE_3))
        .z_index(6)
        .flex_row()
        .items_center()
        .gap(px(SPACE_2))
        .child(reading_control(
            state.clone(),
            language,
            ReadingAction::Edit,
        ))
        .child(reading_control(state, language, ReadingAction::Exit))
}

fn reading_control(state: AppState, language: Language, action: ReadingAction) -> impl IntoElement {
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
    let (label, visible) = action.labels(language);
    prims::press_feedback_with_duration(
        view()
            .test_id(action.test_id())
            .role(AccessibilityRole::Button)
            .focusable(true)
            .optional_label(Some(SharedString::from(label)))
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
            .on_press(move |_: &PressEvent| match action {
                ReadingAction::Edit => state.edit_from_reading(),
                ReadingAction::Exit => state.exit_fullscreen_reading(),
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
