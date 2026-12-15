use std::cell::Cell;
use std::rc::Rc;

use mt_core::settings::Language;
use nsh_base::{TextViewMath, text_view};
use nsh_core::{element::Bounds, prelude::*};

use crate::{
    i18n::{self, Key},
    state::{AppState, BilingualSide, BilingualView},
    ui::{
        preview, prims,
        tokens::{self, FONT_UI, SPACE_2, SPACE_3, SPACE_4, TYPE_PREVIEW, TYPE_PREVIEW_LINE},
    },
};

pub(super) fn pane(
    state: AppState,
    language: Language,
    model: &BilingualView,
    side: BilingualSide,
    left_ref: ElementRef,
    right_ref: ElementRef,
) -> AnyElement {
    let id = match side {
        BilingualSide::Left => "left",
        BilingualSide::Right => "right",
    };
    let scroll_id = format!("bilingual-{id}-scroll");
    let pane_top = Rc::new(Cell::new(0.0f32));
    let pane_top_layout = Rc::clone(&pane_top);
    let offset = Rc::new(Cell::new(0.0f32));
    let offset_scroll = Rc::clone(&offset);
    let offset_layout = Rc::clone(&offset);
    let scroll_state = state.clone();
    let own_ref = match side {
        BilingualSide::Left => left_ref,
        BilingualSide::Right => right_ref,
    };
    let mut scroll_view = scroll()
        .test_id(&scroll_id)
        .element_ref(&own_ref)
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .pb(px(SPACE_4))
        .content_offset(point(Points(0.0), Points(0.0)))
        .on_layout(move |frame: &Bounds<Points>| {
            pane_top_layout.set(frame.origin.y.0);
        })
        .on_scroll(move |event: &ScrollEvent| {
            let y = event.offset.y.0;
            offset_scroll.set(y);
            if let Some((other, target, animated)) = scroll_state.sync_bilingual_scroll(side, y) {
                let follower = match other {
                    BilingualSide::Left => left_ref,
                    BilingualSide::Right => right_ref,
                };
                follower.scroll_to_offset(Points(target), animated);
            }
        });
    provide_context(preview::preview_parts());
    let bilingual = state.bilingual;
    for block in &model.blocks {
        let index = block.index;
        let anchor_state = state.clone();
        let anchor_top = Rc::clone(&pane_top);
        let anchor_offset = Rc::clone(&offset_layout);
        let markdown = if side == BilingualSide::Right {
            block
                .translated
                .clone()
                .unwrap_or_else(|| block.source.clone())
        } else {
            block.source.clone()
        };
        let mut block_view = view()
            .test_id(&format!("bilingual-{id}-block-{index}"))
            .flex_col()
            .pb(px(SPACE_3))
            .on_layout(move |frame: &Bounds<Points>| {
                let start = frame.origin.y.0 - anchor_top.get() + anchor_offset.get();
                anchor_state.record_bilingual_anchor(side, index, start, frame.size.height.0);
            })
            .child(
                text_view()
                    .markdown(move || Some(markdown.clone()))
                    .selectable(true)
                    .render_math(move |math: &TextViewMath| {
                        preview::render_diagram("math", "Math", math.tex.as_ref(), language)
                    })
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_PREVIEW))
                    .line_height(px(TYPE_PREVIEW_LINE))
                    .text_color(move || tokens::palette().ink),
            );
        // The badge reads the live view, not the snapshot this row was
        // built from: an edit flips the block's stale flag without changing
        // the row's key, and only this conditional re-renders.
        block_view = block_view.child(when(
            move || {
                bilingual.with(|slot| {
                    slot.as_ref()
                        .and_then(|view| view.blocks.get(index))
                        .is_some_and(|block| block.stale)
                })
            },
            move || {
                view()
                    .test_id(&format!("bilingual-{id}-stale-{index}"))
                    .child(prims::faint(SharedString::from(i18n::t(
                        language,
                        Key::BilingualStale,
                    ))))
            },
        ));
        scroll_view = scroll_view.child(block_view);
    }
    let label = match side {
        BilingualSide::Left => i18n::t(language, Key::BilingualSource),
        BilingualSide::Right => i18n::t(language, Key::BilingualTranslated),
    };
    view()
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .h(relative(1.0))
        .flex_col()
        .gap(px(SPACE_2))
        .child(prims::faint(SharedString::from(label)))
        .child(scroll_view)
        .into_element()
}
