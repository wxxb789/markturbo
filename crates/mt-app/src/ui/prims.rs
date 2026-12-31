//! Owner lane: foundation.
//!
//! The small primitives every surface composes: ink text at the spec's
//! levels, quiet and primary actions, a text field, a hairline, emitter
//! plates and `kbd` hints.
//!
//! Two rules live here, because every surface must obey them and neither is
//! easy to check by eye:
//!
//! * Local actions never glow. [`quiet_action`] and [`primary_action`] step
//!   their ink and draw the designed focus ring; no colour in them comes from
//!   the heat scale.
//! * Only model output and outbound data emit. [`bloom`], [`halo`] and
//!   [`emitter_plate`] take a [`Heat`] and are the only ways to draw with the
//!   hot/ember colours.

use nsh_base::input;
use nsh_core::{
    Color,
    element::{
        Accessible, AdaptiveColor, AnimatedNode, IntoReactive, ParentElement, ReadSignal,
        SharedString, Styled, Text,
    },
    prelude::*,
};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

use crate::ui::{
    motion::Heat,
    tokens::{self, FONT_INPUT, FONT_SOURCE, FONT_UI, HAIRLINE, TYPE_UI, TYPE_UI_LINE},
};

mod actions;

pub use actions::{ActionOptions, ActionTone, action, danger_action, primary_action, quiet_action};
pub(crate) use actions::{
    hover_duration, press_color_duration, press_feedback, press_feedback_with_duration,
};

/// The native window controls' area, in points: their height (`top`) and the
/// widths they take at the window's left and right edges. Zero while the
/// system title bar is shown; reading it subscribes.
pub fn caption_insets() -> Edges<Points> {
    let area = nsh_core::element::desktop::title_bar();
    if area == Edges::default() {
        // The host's own channel for the main window's area, the
        // environment's: the window's own report wins where there is one.
        nsh_core::element::desktop::main_window().title_bar()
    } else {
        area
    }
}

/// The same colour, fully opaque (a gradient stop, where the plate's opacity
/// carries the heat instead of the colour's alpha).
pub fn opaque(color: Color) -> Color {
    let (r, g, b, _) = color.to_f64();
    Color::rgba(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
        0xff,
    )
}

pub(crate) const UI_TEXT_BOX_H: f32 = TYPE_UI_LINE - 2.0;

fn ui_text(
    content: impl IntoReactive<SharedString>,
    color: impl Fn() -> Color + 'static,
) -> impl IntoElement + Styled {
    text(content)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .text_color(color)
}

/// Body ink at the UI size and line height: your own text and the labels that
/// are not quiet.
pub fn ink(content: impl IntoReactive<SharedString>) -> impl IntoElement + Styled {
    ui_text(content, || tokens::palette().ink)
}

/// Resting ink: quiet local actions and captions.
pub fn rest(content: impl IntoReactive<SharedString>) -> impl IntoElement + Styled {
    ui_text(content, || tokens::palette().ink_rest)
}

/// Caption ink: the quietest text that must still be read (hints,
/// disclosures, secondary lines), at 4.5:1 or better on every ground.
pub fn faint(content: impl IntoReactive<SharedString>) -> impl IntoElement + Styled {
    ui_text(content, || tokens::palette().ink_caption)
}

/// Source-mode ink: Martian Mono at 14/24, in the given colour.
pub fn source_ink(
    content: impl IntoReactive<SharedString>,
    color: impl IntoReactive<AdaptiveColor>,
) -> impl IntoElement {
    text(content)
        .font_family(FONT_SOURCE)
        .text_size(px(tokens::TYPE_SOURCE))
        .line_height(px(tokens::TYPE_SOURCE_LINE))
        .text_color(color)
}

pub(crate) fn script_text(
    content: impl IntoReactive<SharedString>,
    base_size: f32,
    base_weight: nsh_core::element::FontWeight,
    optics: tokens::CjkOptics,
) -> Text {
    if optics.is_unchanged() {
        return text(content);
    }
    let runs = content.into_reactive().map(|content| script_runs(&content));
    text("").child(each(
        move || runs.get(),
        |run: &ScriptRun| (run.index, run.is_cjk),
        move |run: ReadSignal<ScriptRun>, _| {
            let current = run.get();
            let span = text(move || run.get().text.clone())
                .text_size(px(optics.size(base_size, current.is_cjk)))
                .font_weight(optics.weight(base_weight, current.is_cjk));
            if current.is_cjk && optics.changes_weight() {
                // FONT_MODEL's Windows fallback starts with a fixed DengXian Light face.
                span.font_family(FONT_UI)
            } else {
                span
            }
        },
    ))
}

#[derive(Clone, PartialEq)]
struct ScriptRun {
    index: usize,
    is_cjk: bool,
    text: String,
}

fn script_runs(content: &str) -> Vec<ScriptRun> {
    let graphemes = content.graphemes(true);
    let mut previous = graphemes.clone().find_map(cjk_script).unwrap_or(false);
    let mut runs: Vec<ScriptRun> = Vec::new();
    for grapheme in graphemes {
        let is_cjk = cjk_script(grapheme).unwrap_or(previous);
        previous = is_cjk;
        match runs.last_mut() {
            Some(run) if run.is_cjk == is_cjk => run.text.push_str(grapheme),
            _ => runs.push(ScriptRun {
                index: runs.len(),
                is_cjk,
                text: grapheme.to_owned(),
            }),
        }
    }
    runs
}

fn cjk_script(grapheme: &str) -> Option<bool> {
    match grapheme.chars().next().map(|character| character.script()) {
        Some(
            Script::Bopomofo | Script::Han | Script::Hangul | Script::Hiragana | Script::Katakana,
        ) => Some(true),
        Some(Script::Common | Script::Inherited) | None => None,
        Some(_) => Some(false),
    }
}

/// A text field per spec: no plate of its own, a 1px hairline under it, ink
/// text at the UI size, and the field's ground transparent so the room shows
/// through.
pub fn text_field(
    test_id: &str,
    label: &'static str,
    value: impl IntoReactive<String>,
    placeholder: impl IntoReactive<String>,
    on_change: impl Fn(&str) + 'static,
    on_blur: impl Fn() + 'static,
) -> impl ParentElement {
    view()
        .flex_col()
        .child(
            input()
                .test_id(test_id)
                .label(SharedString::from(label))
                .value(value)
                .auto_correct(false)
                .placeholder(placeholder)
                .font_family(FONT_INPUT)
                .text_size(px(TYPE_UI))
                // The field is one UI line box, its rule included; the
                // intrinsic height is the platform's.
                .h(px(TYPE_UI_LINE - HAIRLINE))
                .bg(Color::TRANSPARENT)
                .on_change(move |text: &str| on_change(text))
                .on_blur(on_blur)
                .w_full(),
        )
        .child(hairline())
}

/// The 1px 8% rule that is this direction's only divider.
pub fn hairline() -> impl IntoElement {
    view()
        .w_full()
        .h(px(HAIRLINE))
        .bg(move || tokens::palette().hairline)
}

/// A keyboard hint: `kbd`, Martian Mono 11px with a hairline around it.
pub fn kbd(key: &'static str) -> impl IntoElement {
    view()
        .px(px(tokens::SPACE_1))
        .border(px(HAIRLINE))
        .border_color(move || tokens::palette().ink_caption)
        .bg(Color::TRANSPARENT)
        .child(
            text(key)
                .font_family(FONT_SOURCE)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(move || tokens::palette().ink),
        )
}

/// An emitter's plate. In light theme it is a plate brighter than the room
/// (`#FFFDF7` on `#F2F0EB`); in dark theme there is no plate — the under-bloom
/// is the light — so nothing is drawn.
pub fn emitter_plate(content: impl IntoElement) -> impl IntoElement {
    view()
        .bg(move || {
            let p = tokens::palette();
            if p.is_dark {
                Color::TRANSPARENT
            } else {
                p.emitter_plate
            }
        })
        .child(content)
}

/// The tight under-bloom under an emitter: a statically feathered plate whose
/// opacity follows the heat. Its geometry, its feathering and its blur never
/// change — only how strongly it shows.
///
/// (nsh binds a plate's colour, not a gradient's stops, so the plate is drawn
/// in the hot hue and the temperature reaches the eye through the glyphs and
/// through this plate's opacity.)
pub fn bloom(heat: Heat, height: f32) -> impl IntoElement {
    bloom_plate(heat, height, None)
}

/// [`bloom`] with a selector on the plate whose opacity the heat drives, so a
/// headless test measures the real bloom rather than a wrapper.
pub fn named_bloom(test_id: &'static str, heat: Heat, height: f32) -> impl IntoElement {
    bloom_plate(heat, height, Some(test_id))
}

fn bloom_plate(heat: Heat, height: f32, test_id: Option<&'static str>) -> impl IntoElement {
    let alpha = heat.levels(0.0, BLOOM_EMBER, BLOOM_HOT);
    let mut plate = view()
        .h(px(height))
        .w_full()
        .bg_linear_to_b()
        .gradient_from(Color::TRANSPARENT)
        .gradient_via(move || opaque(tokens::palette().hot_bloom))
        .gradient_to(Color::TRANSPARENT);
    if let Some(test_id) = test_id {
        plate = plate.test_id(test_id);
    }
    plate.bind_opacity(&alpha)
}

/// The faint halo plate, capped at 6% and 24px: only the single HOT item has
/// one.
pub fn halo(heat: Heat) -> impl IntoElement {
    let alpha = heat.levels(0.0, 0.0, HALO);
    view()
        .absolute()
        .inset(px(-tokens::SPACE_4))
        .bg_radial()
        .gradient_from(move || tokens::palette().halo)
        .gradient_to(Color::TRANSPARENT)
        .bind_opacity(&alpha)
}

/// The under-bloom's alphas at the two ends of the heat scale (the spec's 30%
/// hot, 18% ember).
const BLOOM_HOT: f32 = 0.30;
const BLOOM_EMBER: f32 = 0.18;
/// The halo's cap.
const HALO: f32 = 0.06;

/// An animated node interpolating `cold`..`hot` for a caller that mixes its
/// own scale.
pub fn heat_levels(heat: Heat, cold: f32, ember: f32, hot: f32) -> AnimatedNode {
    heat.levels(cold, ember, hot)
}
