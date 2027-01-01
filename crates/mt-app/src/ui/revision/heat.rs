//! The proposal's light, drawn in Rust: its colours and plates are bound to the
//! docked hunk's animated heat.

use nsh_core::prelude::*;

use crate::ui::{
    prims,
    revision::revision_heat,
    tokens::{self, TYPE_SOURCE, TYPE_SOURCE_LINE},
};

pub(crate) fn register(registry: &mut Registry) {
    registry.register::<RevisionAddedLine>();
    registry.register::<RevisionBloom>();
    registry.register::<RevisionHalo>();
}

#[derive(Clone, PartialEq, Props)]
pub struct RevisionAddedLineProps {
    /// One line of the proposed text.
    pub content: Prop<SharedString>,
}

#[component]
pub fn RevisionAddedLine(props: RevisionAddedLineProps) -> impl IntoElement {
    view().w_full().flex_col().child(dynamic(move || {
        let added = revision_heat().get().0.glyph(
            tokens::adaptive_color(|palette| palette.ink),
            tokens::adaptive_color(|palette| palette.ember),
            tokens::adaptive_color(|palette| palette.added),
        );
        text(props.content.get())
            .font_family(tokens::FONT_SOURCE)
            .text_size(px(TYPE_SOURCE))
            .line_height(px(TYPE_SOURCE_LINE))
            .text_color(move || tokens::palette().added)
            .bind_color(&added)
    }))
}

#[component]
pub fn RevisionBloom() -> impl IntoElement {
    view()
        .w_full()
        .flex_col()
        .child(dynamic(move || prims::bloom(revision_heat().get().0, 6.0)))
}

/// Halo plate kept off the pointer so rows above/below remain clickable where it bleeds.
#[component]
pub fn RevisionHalo() -> impl IntoElement {
    view()
        .absolute()
        .inset(px(0.0))
        .pointer_events(PointerEvents::None)
        .child(dynamic(move || prims::halo(revision_heat().get().0)))
}
