//! Model text and its bloom, drawn in Rust: the colours are bound to the
//! emitter's animated value and CJK runs carry their own size and weight.

use mt_core::settings::Language;
use nsh_core::{EllipsizeMode, element::AdaptiveColor, prelude::*};

use crate::ui::{
    motion::Heat,
    prims,
    review::emitters,
    tokens::{self, TYPE_MODEL, TYPE_MODEL_LINE, TYPE_UI, TYPE_UI_LINE, WEIGHT_MODEL},
};

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<ReviewVoice>();
    registry.register::<ReviewHeatLine>();
    registry.register::<ReviewPriority>();
    registry.register::<ReviewBloom>();
}

#[derive(Clone, PartialEq, Props)]
pub struct ReviewTextProps {
    /// The model's words.
    pub content: Prop<SharedString>,
    /// `goal`, `question:<ordinal>` or `finding:<index>`.
    pub emitter: Prop<SharedString>,
    /// Whether the result's source moved on.
    pub stale: Prop<bool>,
}

#[derive(Clone, PartialEq, Props)]
pub struct ReviewHeatLineProps {
    /// The model's words.
    pub content: Prop<SharedString>,
    /// `goal`, `question:<ordinal>` or `finding:<index>`.
    pub emitter: Prop<SharedString>,
    /// Whether the result's source moved on.
    pub stale: Prop<bool>,
    /// Whether the words are cut to one line.
    pub one_line: Prop<bool>,
}

#[derive(Clone, PartialEq, Props)]
pub struct ReviewBloomProps {
    /// `finding:<index>`.
    pub emitter: Prop<SharedString>,
}

fn heat_of(emitter: &str) -> Heat {
    let emitters = emitters().get();
    let (kind, index) = emitter.split_once(':').unwrap_or((emitter, ""));
    let index = index.parse::<usize>().ok();
    match kind {
        "goal" => emitters.goal,
        "finding" => index
            .and_then(|index| emitters.findings.get(index).cloned())
            .unwrap_or_default(),
        // Question heats are kept in display order.
        _ => index
            .and_then(|slot| emitters.questions.get(slot).cloned())
            .unwrap_or_default(),
    }
}

fn language() -> Language {
    crate::host::state().settings.get().language
}

fn heat_colors(stale: bool) -> (AdaptiveColor, AdaptiveColor, AdaptiveColor) {
    let cold = if stale {
        tokens::adaptive_color(|palette| palette.afterimage_ink)
    } else {
        tokens::adaptive_color(|palette| palette.ink)
    };
    (
        cold,
        tokens::adaptive_color(|palette| palette.ember),
        tokens::adaptive_color(|palette| palette.hot),
    )
}

fn line_height(size: f32, latin: f32) -> f32 {
    if language() == Language::Chinese {
        size * tokens::CJK_LINE_FACTOR
    } else {
        latin
    }
}

/// Model voice (22/30, 1.75 line height for Chinese). When `stale`, the
/// afterimage becomes the cold level so words drain with the column afterimage.
#[component]
pub fn ReviewVoice(props: ReviewTextProps) -> impl IntoElement {
    view().w_full().flex_col().child(dynamic(move || {
        let (ink, ember, hot) = heat_colors(props.stale.get());
        let heat = heat_of(&props.emitter.get());
        prims::script_text(
            props.content.get(),
            TYPE_MODEL,
            WEIGHT_MODEL,
            tokens::CJK_OPTICS,
        )
        .font_family(tokens::FONT_MODEL)
        .font_weight(WEIGHT_MODEL)
        .text_size(px(TYPE_MODEL))
        .line_height(move || px(line_height(TYPE_MODEL, TYPE_MODEL_LINE)))
        .text_color(move || tokens::palette().ink)
        .bind_color(&heat.glyph(ink, ember, hot))
    }))
}

/// UI-size line following a heat. `one_line` ellipsizes cooled question words
/// so the state marker keeps its room.
#[component]
pub fn ReviewHeatLine(props: ReviewHeatLineProps) -> impl IntoElement {
    view().flex_col().child(dynamic(move || {
        let (ink, ember, hot) = heat_colors(props.stale.get());
        let heat = heat_of(&props.emitter.get());
        let line = text(props.content.get())
            .font_family(tokens::FONT_UI)
            .text_size(px(TYPE_UI))
            .line_height(move || px(line_height(TYPE_UI, TYPE_UI_LINE)))
            .text_color(move || tokens::palette().ink)
            .bind_color(&heat.glyph(ink, ember, hot));
        if props.one_line.get() {
            line.number_of_lines(1u32)
                .text_overflow(EllipsizeMode::Tail)
        } else {
            line
        }
    }))
}

/// A question's priority word: ember when cooled, never plain ink while fresh.
#[component]
pub fn ReviewPriority(props: ReviewTextProps) -> impl IntoElement {
    view().flex_col().child(dynamic(move || {
        let stale = props.stale.get();
        let heat = heat_of(&props.emitter.get());
        // Stale uses afterimage as the cold level so the label drains with the text.
        let cold = if stale {
            tokens::adaptive_color(|palette| palette.afterimage_ink)
        } else {
            tokens::adaptive_color(|palette| palette.ember)
        };
        text(props.content.get())
            // Each Grotesk weight is registered under its own legacy family on Windows.
            .font_family(tokens::FONT_MEDIUM)
            .text_size(px(TYPE_UI))
            .line_height(move || px(line_height(TYPE_UI, TYPE_UI_LINE)))
            .font_weight(tokens::WEIGHT_MEDIUM)
            .text_color(move || tokens::palette().ink)
            .bind_color(&heat.glyph(
                cold,
                tokens::adaptive_color(|palette| palette.ember),
                tokens::adaptive_color(|palette| palette.hot),
            ))
    }))
}

/// Bloom tracks heat so stale drain fades it with the words.
#[component]
pub fn ReviewBloom(props: ReviewBloomProps) -> impl IntoElement {
    view().w_full().flex_col().child(dynamic(move || {
        prims::bloom(heat_of(&props.emitter.get()), 6.0)
    }))
}
