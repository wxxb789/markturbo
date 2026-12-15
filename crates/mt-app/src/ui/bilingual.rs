//! Owner lane: bilingual reading.
//!
//! Two aligned reading panes. The left follows the active view mode: the
//! rendered source in Preview and Full-Screen Reading, and the mounted editor
//! in Split/Edit (the shell keeps it). The right is always the rendered
//! translation. A Copy action reassembles the translated Markdown without
//! touching the source tab.
//!
//! Scroll alignment is block-anchored: each pane reports its blocks' content
//! positions, the leader maps one offset through the paired anchors, and the
//! follower's programmatic echo is ignored once. Only a model answer emits
//! light.

use std::cell::Cell;
use std::rc::Rc;

use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::{
    i18n::{self, Key},
    state::{AppState, BilingualSide, BilingualView},
    ui::{
        motion, prims,
        tokens::{SPACE_2, SPACE_3, SPACE_4, TYPE_UI_LINE},
    },
};

use self::pane::pane;

mod pane;

#[cfg(test)]
mod tests;

pub(crate) fn surface(state: AppState, language: Language) -> AnyElement {
    let views = state.bilingual;
    let rows_state = state;
    let heat = motion::Heat::cold();
    let last_arrival = Rc::new(Cell::new(None::<(u64, u64, u64)>));
    each(
        move || views.get().into_iter().collect::<Vec<_>>(),
        |model: &BilingualView| {
            (
                model.tab_id,
                model.revision,
                model.awaiting,
                model.model_output,
                model.blocks.len(),
                model.target.clone(),
            )
        },
        move |model: ReadSignal<BilingualView>, _| {
            surface_body(
                rows_state.clone(),
                language,
                model.get(),
                heat.clone(),
                last_arrival.clone(),
            )
        },
    )
    .into_element()
}

fn surface_body(
    state: AppState,
    language: Language,
    model: BilingualView,
    heat: motion::Heat,
    last_arrival: Rc<Cell<Option<(u64, u64, u64)>>>,
) -> AnyElement {
    let heat_effect = heat.clone();
    let effect_state = state.clone();
    effect(move || {
        let Some(current) = effect_state.bilingual.get() else {
            return;
        };
        let key = (current.tab_id, current.revision);
        match last_arrival.get() {
            Some((tab, revision, seen)) if (tab, revision) == key => {
                if current.model_output && current.arrival > seen {
                    last_arrival.set(Some((tab, revision, current.arrival)));
                    heat_effect.ignite();
                }
            }
            _ => last_arrival.set(Some((key.0, key.1, current.arrival))),
        }
    });
    let close_state = state.clone();
    let copy_state = state.clone();
    let has_translation = model.has_translation();
    let target_label = model.target.clone();
    let status = if model.awaiting {
        i18n::t(language, Key::BilingualTranslating)
    } else if model.model_output {
        ""
    } else {
        i18n::t(language, Key::BilingualFromCache)
    };
    let mut body = view()
        .test_id("bilingual-surface")
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .flex_col()
        .child(
            view()
                .test_id("bilingual-header")
                .flex_row()
                .items_center()
                .flex_wrap()
                .w_full()
                .gap(px(SPACE_3))
                .py(px(SPACE_2))
                .child(prims::rest(i18n::t(language, Key::BilingualTranslation)))
                .child(prims::faint(move || {
                    SharedString::from(target_label.clone())
                }))
                .child(view().flex_1())
                .child(when(
                    move || has_translation,
                    move || {
                        let state = copy_state.clone();
                        prims::quiet_action(
                            "bilingual-copy",
                            i18n::t(language, Key::BilingualCopy),
                            move || {
                                state.copy_bilingual();
                            },
                        )
                    },
                ))
                .child(prims::quiet_action(
                    "bilingual-close",
                    i18n::t(language, Key::BilingualClose),
                    move || close_state.close_bilingual(),
                )),
        )
        .child(
            view()
                .test_id("bilingual-status")
                .min_h(px(TYPE_UI_LINE))
                .child(prims::faint(move || SharedString::from(status))),
        );
    if model.model_output {
        body = body.child(
            view().test_id("bilingual-heat").h(px(2.0)).w_full().child(
                view()
                    .test_id("bilingual-bloom")
                    .h(px(2.0))
                    .w_full()
                    .child(prims::bloom(heat.clone(), 2.0)),
            ),
        );
    }
    let rendered_state = state.clone();
    let left_ref = element_ref();
    let right_ref = element_ref();
    state.attach_bilingual_right(right_ref);
    body.child(
        view()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex_row()
            .gap(px(SPACE_4))
            .child(when(move || rendered_state.bilingual_rendered_source(), {
                let state = state.clone();
                let model = model.clone();
                move || {
                    pane(
                        state.clone(),
                        language,
                        &model,
                        BilingualSide::Left,
                        left_ref,
                        right_ref,
                    )
                }
            }))
            .child(pane(
                state,
                language,
                &model,
                BilingualSide::Right,
                left_ref,
                right_ref,
            )),
    )
    .into_element()
}
