//! Applied-source row UI and its white-hot outbound light emitter.

use std::{cell::Cell, path::PathBuf};

use mt_core::settings::Language;
use nsh_base::{button, checkbox};
use nsh_core::{
    Color,
    element::{AdaptiveColor, AnimatedNode, AnimatedValue, animated_value},
    prelude::*,
};

use crate::{
    i18n::{self, Key},
    state::AppState,
    ui::{
        motion::{
            EASE_IN_OUT, EASE_OUT, IGNITE_MS, LINEAR, OUTBOUND_DECAY_MS, REDUCED_CROSSFADE_MS,
            reduced_now,
        },
        prims,
        tokens::{
            self, FONT_SOURCE, FONT_UI, HAIRLINE, SPACE_1, SPACE_2, TYPE_SOURCE, TYPE_SOURCE_LINE,
            TYPE_UI, TYPE_UI_LINE,
        },
    },
};

use super::{
    copy::{S, hide_text_label, open_label, s, show_text_label},
    model::SourceRow,
};

/// Order-number gutter width so numbers align and scope lines hang under paths.
const ORDINAL_W: f32 = 20.0;

pub(super) fn source_block(
    state: AppState,
    language: Language,
    expanded: Signal<Option<PathBuf>>,
    row: ReadSignal<SourceRow>,
) -> impl IntoElement {
    let light_selection = state.context_selected;
    let index = row.get_untracked().index;
    let lit_now = light_selection.read_only().get_untracked().contains(&index);
    let light = Outbound::at(if lit_now { 1.0 } else { 0.0 });
    let lit_before = Cell::new(lit_now);
    effect(move || {
        let lit = light_selection.get().contains(&index);
        if lit != lit_before.get() {
            lit_before.set(lit);
            if lit {
                light.ignite();
            } else {
                light.decay();
            }
        }
    });
    let detail_row = row;
    let text_state = state.clone();
    let toggle_state = state;
    view()
        .flex_col()
        .gap(px(SPACE_1))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(SPACE_2))
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .child(
                            view()
                                .flex_row()
                                .items_center()
                                .gap(px(SPACE_2))
                                .child(ordinal(row, light))
                                .child(path_expand(language, expanded, row, light)),
                        )
                        .child(underline(light)),
                )
                .child(include_toggle(toggle_state, language, row)),
        )
        .child(
            view().pl(px(ORDINAL_W + SPACE_2)).child(
                text(move || detail_row.get().detail)
                    .font_family(tokens::FONT_UI)
                    .text_size(px(tokens::TYPE_UI))
                    .line_height(px(tokens::TYPE_UI_LINE))
                    .text_color(move || tokens::palette().ink_caption)
                    .child(tokens::mono_count(text(move || {
                        detail_row.get().count.clone().unwrap_or_default()
                    }))),
            ),
        )
        .child(when(
            move || expanded.get().as_deref() == Some(row.get_untracked().path.as_path()),
            move || source_text(text_state.clone(), language, row),
        ))
}

/// Outbound-data light (`Palette::leaving`), white-hot while included and plain
/// ambient ink when excluded. Adaptive stops follow theme changes without rebuild.
#[derive(Clone, Copy)]
struct Outbound(AnimatedValue);

impl Outbound {
    fn at(level: f32) -> Self {
        Self(animated_value(level))
    }

    fn ignite(&self) {
        self.0.stop();
        if reduced_now() {
            self.0.timing(1.0, REDUCED_CROSSFADE_MS, EASE_IN_OUT);
            return;
        }
        self.0.timing(1.0, IGNITE_MS, LINEAR);
    }

    fn decay(&self) {
        self.0.stop();
        if reduced_now() {
            self.0.timing(0.0, REDUCED_CROSSFADE_MS, EASE_IN_OUT);
            return;
        }
        self.0.timing(0.0, OUTBOUND_DECAY_MS, EASE_OUT);
    }

    fn glyph(&self, ink: AdaptiveColor) -> AnimatedNode {
        self.0.interpolate_colors(&[0.0, 1.0], &[ink, white_hot()])
    }

    fn filament(&self) -> AnimatedNode {
        self.0
            .interpolate_colors(&[0.0, 1.0], &[AdaptiveColor::TRANSPARENT, white_hot()])
    }
}

fn adaptive(light: Color, dark: Color) -> AdaptiveColor {
    AdaptiveColor::new(light, dark)
}

fn white_hot() -> AdaptiveColor {
    adaptive(tokens::LIGHT.leaving, tokens::DARK.leaving)
}

fn underline(light: Outbound) -> impl IntoElement {
    let filament = light.filament();
    view().w_full().h(px(HAIRLINE)).bind_background(&filament)
}

fn ordinal(row: ReadSignal<SourceRow>, light: Outbound) -> impl IntoElement {
    let ink = light.glyph(adaptive(tokens::LIGHT.ink, tokens::DARK.ink));
    view().w(px(ORDINAL_W)).flex_shrink_0().child(
        text(move || row.get().number.to_string())
            .font_family(FONT_SOURCE)
            .text_size(px(TYPE_SOURCE))
            .line_height(px(TYPE_SOURCE_LINE))
            .bind_color(&ink),
    )
}

fn path_expand(
    language: Language,
    expanded: Signal<Option<PathBuf>>,
    row: ReadSignal<SourceRow>,
    light: Outbound,
) -> impl IntoElement {
    let index = row.get_untracked().index;
    let path = row.get_untracked().path.clone();
    let ink = light.glyph(adaptive(tokens::LIGHT.ink_rest, tokens::DARK.ink_rest));
    view()
        .test_id(&format!("context-source-{index}"))
        .flex_1()
        .min_w(px(0.0))
        .bg(Color::TRANSPARENT)
        .child(
            prims::press_feedback(
                button()
                    .accessibility_label(move || {
                        let label = row.get_untracked().path_label.clone();
                        let open =
                            expanded.get().as_deref() == Some(row.get_untracked().path.as_path());
                        Some(SharedString::from(if open {
                            hide_text_label(language, &label)
                        } else {
                            show_text_label(language, &label)
                        }))
                    })
                    .w_full()
                    .px(px(0.0))
                    .py(px(0.0))
                    .bg(Color::TRANSPARENT)
                    .rounded(px(0.0))
                    .cursor_pointer()
                    .hover(|style| style.text_color(|| tokens::palette().ink).underline())
                    .focus_visible(|style| style.text_color(|| tokens::palette().ink).underline())
                    .on_press(move || {
                        let path = path.clone();
                        expanded.update(move |open| {
                            *open = (open.as_deref() != Some(path.as_path())).then_some(path);
                        });
                    }),
            )
            .child(
                text(move || row.get().path_label.clone())
                    .font_family(FONT_SOURCE)
                    .text_size(px(TYPE_SOURCE))
                    .line_height(px(TYPE_SOURCE_LINE))
                    .bind_color(&ink)
                    .w_full()
                    .truncate(),
            ),
        )
}

fn source_text(
    state: AppState,
    language: Language,
    row: ReadSignal<SourceRow>,
) -> impl IntoElement {
    let index = row.get_untracked().index;
    let path = row.get_untracked().path.clone();
    let name = {
        let path = row.get_untracked().path_label.clone();
        SharedString::from(open_label(language, &path))
    };
    view()
        .flex_col()
        .gap(px(SPACE_2))
        .pl(px(ORDINAL_W + SPACE_2))
        .child(when(
            move || row.get().preview.is_some(),
            move || {
                prims::source_ink(
                    move || row.get().preview.clone().unwrap_or_default(),
                    move || tokens::palette().ink_rest,
                )
            },
        ))
        .child(prims::action(
            &format!("context-open-{index}"),
            i18n::t(language, Key::Open),
            prims::ActionTone::Quiet,
            prims::ActionOptions {
                name: Some(name.into_reactive()),
                ..Default::default()
            },
            move || state.open_file(path.clone()),
        ))
}

fn include_toggle(
    state: AppState,
    language: Language,
    row: ReadSignal<SourceRow>,
) -> impl IntoElement {
    let index = row.get_untracked().index;
    let selected_signal = state.context_selected;
    let changed_state = state;
    let selected = move || selected_signal.get().contains(&index);
    let name = move || {
        Some(SharedString::from(i18n::effective_context_choice_label(
            language,
            selected_signal.get().contains(&index),
        )))
    };
    when(
        move || row.get().includable,
        move || {
            let changed = changed_state.clone();
            view()
                .test_id(&format!("context-include-{index}"))
                .flex_shrink_0()
                .bg(Color::TRANSPARENT)
                .child(
                    prims::press_feedback(
                        checkbox()
                            .checked(selected)
                            .on_change(move |next: &bool| {
                                if *next != changed.context_selected.get().contains(&index) {
                                    changed.toggle_context_source(index);
                                }
                            })
                            .accessibility_label(name)
                            .flex_row()
                            .items_center()
                            .gap(px(SPACE_2))
                            .px(px(SPACE_1))
                            .py(px(SPACE_1))
                            .bg(Color::TRANSPARENT)
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .focus_visible(|style| style.underline())
                            .indicator(
                                view()
                                    .w(px(11.0))
                                    .h(px(11.0))
                                    .border(px(HAIRLINE))
                                    .border_color(move || {
                                        if selected() {
                                            tokens::palette().ink
                                        } else {
                                            tokens::palette().ink_caption
                                        }
                                    })
                                    .bg(move || {
                                        if selected() {
                                            tokens::palette().ink
                                        } else {
                                            Color::TRANSPARENT
                                        }
                                    }),
                            ),
                    )
                    .child(
                        text(s(S::IncludeInReview, language))
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_UI))
                            .line_height(px(TYPE_UI_LINE))
                            .text_color(move || {
                                if selected() {
                                    tokens::palette().ink
                                } else {
                                    tokens::palette().ink_rest
                                }
                            }),
                    ),
                )
        },
    )
}
