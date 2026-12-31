use nsh_core::prelude::*;

use crate::{
    companion::{Companion, CompanionStatus},
    ui::{
        prims,
        tokens::{self, CJK_OPTICS_CAPTURE_VARIANTS, FONT_MODEL, FONT_UI, WEIGHT_MODEL},
    },
};

pub(crate) const CAPTURE_ENV: &str = "MARKTURBO_GOAL17_CJK_OPTICS";
const CAPTURE_VIEW_ID: &str = "goal17-cjk-optics";
const PARAGRAPH: &str = include_str!("cjk-optics-paragraph.txt");

pub(crate) fn capture_requested() -> bool {
    std::env::var_os(CAPTURE_ENV).is_some_and(|value| value == "1")
}

pub(crate) fn capture(companion: Companion) -> View {
    set_color_scheme(nsh_core::platform::Appearance::Light);
    let paragraph = SharedString::from(PARAGRAPH.trim());
    let status = companion.status;
    view()
        .test_id(CAPTURE_VIEW_ID)
        .label("CJK optical sizing comparison")
        .flex_1()
        .h(relative(1.0))
        .w_full()
        .px(px(tokens::SPACE_5))
        .flex_col()
        .justify_center()
        .items_center()
        .gap(px(tokens::SPACE_4))
        .bg(move || tokens::palette().room)
        .text_color(move || tokens::palette().ink)
        .child(prims::ink("CJK optical sizing"))
        .child(
            view()
                .test_id("cjk-optics-font-status")
                .label("CJK companion font status")
                .child(prims::faint(move || {
                    SharedString::from(match status.get() {
                        CompanionStatus::Installed => "CJK companion font loaded",
                        CompanionStatus::Applying => "Loading CJK companion font",
                        _ => "CJK companion font unavailable",
                    })
                })),
        )
        .child(
            view()
                .w_full()
                .flex_row()
                .items_start()
                .gap(px(tokens::SPACE_4))
                .children(CJK_OPTICS_CAPTURE_VARIANTS.into_iter().map(|variant| {
                    view()
                        .test_id(variant.id)
                        .label(variant.label)
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .gap(px(tokens::SPACE_3))
                        .child(
                            text(variant.label)
                                .font_family(FONT_UI)
                                .font_weight(tokens::WEIGHT_MEDIUM)
                                .text_size(px(tokens::TYPE_UI))
                                .line_height(px(tokens::TYPE_UI_LINE)),
                        )
                        .child(
                            prims::script_text(
                                paragraph.clone(),
                                tokens::TYPE_MODEL,
                                WEIGHT_MODEL,
                                variant.optics,
                            )
                            .font_family(FONT_MODEL)
                            .font_weight(WEIGHT_MODEL)
                            .text_size(px(tokens::TYPE_MODEL))
                            .line_height(px(tokens::TYPE_MODEL_LINE)),
                        )
                })),
        )
}
