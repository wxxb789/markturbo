use mt_core::settings::Language;
use nsh_base::input;
use nsh_core::{Color, prelude::*};

use crate::ui::{
    prims, room, shell,
    tokens::{FONT_INPUT, TYPE_UI},
};

use super::{
    copy::{S, s},
    palette::{self, Palette},
};

/// The palette's field. It stays a Rust view because it is the palette's focus:
/// closing an overlay above hands the keyboard back to this input itself.
#[component]
pub fn PaletteInput() -> impl IntoElement {
    let state = crate::host::state();
    let palette: Palette = shell::palette(&state);
    let language = computed({
        let state = state.clone();
        move || state.settings.get().language
    });
    field(state, language, palette)
}

fn field(
    state: crate::state::AppState,
    language: Memo<Language>,
    palette: Palette,
) -> impl IntoElement {
    let value_state = state.clone();
    let change_state = state.clone();
    let submit_state = state.clone();
    let key_state = state.clone();
    let reference = element_ref();
    state.attach_palette_view(reference);
    view()
        .flex_col()
        .child(
            input()
                .test_id("palette-input")
                .element_ref(&reference)
                .label(move || SharedString::from(s(S::FindFile, language.get())))
                .value(move || palette.text(&value_state))
                .auto_correct(false)
                .placeholder(move || s(S::FindFile, language.get()).to_owned())
                .font_family(FONT_INPUT)
                .text_size(px(TYPE_UI))
                .bg(Color::TRANSPARENT)
                .w_full()
                .auto_focus(true)
                .on_change(move |text: &str| palette.set_text(&change_state, text))
                .on_submit(move |_: &str| {
                    palette::submit(&submit_state, palette, language.get_untracked())
                })
                .on_key_press(move |key: &str| {
                    if key == "Escape" {
                        room::escape(&key_state);
                    }
                }),
        )
        .child(prims::hairline())
}
