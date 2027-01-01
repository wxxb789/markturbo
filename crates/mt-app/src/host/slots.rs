//! Places TSX content inside Rust-composed regions: the root hands one render
//! function to [`Slots`], and a region asks for a surface by name.

use nsh_core::{element::Rendered, prelude::*};

#[derive(Clone, PartialEq, Props)]
pub struct SlotsProps {
    /// Draws the surface a Rust region asks for by name.
    pub render: Prop<Option<Renderer<SharedString>>>,
}

/// Draws nothing itself: holds the root's render function for [`slot`].
#[component]
pub fn Slots(props: SlotsProps) -> impl IntoElement {
    let renderer = global::<Option<Renderer<SharedString>>>();
    effect(move || renderer.set(props.render.get()));
    view().absolute()
}

/// The surface `name`, in a column that takes its content's height and may
/// shrink. Empty for the Rust root, which has no render function. A name may
/// be placed only once at a time.
pub(crate) fn slot(name: &'static str) -> impl IntoElement {
    slot_with(name, |place| {
        place.w_full().flex_col().flex_shrink(1.0).min_h(px(0.0))
    })
}

/// [`slot`] in a view styled by `style`.
pub(crate) fn slot_with(
    name: &'static str,
    style: impl Fn(Rendered) -> Rendered + 'static,
) -> impl IntoElement {
    let renderer = global::<Option<Renderer<SharedString>>>();
    dynamic(move || {
        renderer
            .get()
            .map(|renderer| style(renderer.render(name, SharedString::from(name))))
    })
}
