use nsh_core::prelude::*;

use crate::ui::{
    motion,
    tokens::{self, *},
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Ui>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct DesignTokens {
    pub font_ui: String,
    pub font_medium: String,
    pub font_model: String,
    pub font_source: String,
    pub weight_ui: u32,
    pub weight_medium: u32,
    pub type_ui: f32,
    pub type_ui_line: f32,
    pub space1: f32,
    pub space2: f32,
    pub space3: f32,
    pub space4: f32,
    pub hairline: f32,
    pub title_row_h: f32,
    pub rail_w: f32,
    pub column_gap: f32,
    pub view_glyph_w: f32,
    pub view_glyph_h: f32,
    pub view_needle_w: f32,
    pub hover_ms: f32,
    pub press_release_ms: f32,
    pub menu_enter_ms: f32,
    pub menu_exit_ms: f32,
    pub menu_scale: f32,
    pub reduced_crossfade_ms: f32,
    pub ease_out: Vec<f32>,
}

#[module]
pub struct Ui;

#[module]
impl Ui {
    pub fn tokens() -> DesignTokens {
        DesignTokens {
            font_ui: tokens::FONT_UI.to_owned(),
            font_medium: tokens::FONT_MEDIUM.to_owned(),
            font_model: tokens::FONT_MODEL.to_owned(),
            font_source: tokens::FONT_SOURCE.to_owned(),
            weight_ui: tokens::WEIGHT_UI.0.into(),
            weight_medium: tokens::WEIGHT_MEDIUM.0.into(),
            type_ui: TYPE_UI,
            type_ui_line: TYPE_UI_LINE,
            space1: SPACE_1,
            space2: SPACE_2,
            space3: SPACE_3,
            space4: SPACE_4,
            hairline: HAIRLINE,
            title_row_h: TITLE_ROW_H,
            rail_w: RAIL_W,
            column_gap: COLUMN_GAP,
            view_glyph_w: VIEW_GLYPH_W,
            view_glyph_h: VIEW_GLYPH_H,
            view_needle_w: VIEW_NEEDLE_W,
            hover_ms: motion::HOVER_MS,
            press_release_ms: motion::PRESS_RELEASE_MS,
            menu_enter_ms: motion::MENU_ENTER_MS,
            menu_exit_ms: motion::MENU_EXIT_MS,
            menu_scale: motion::MENU_SCALE,
            reduced_crossfade_ms: motion::REDUCED_CROSSFADE_MS,
            ease_out: motion::EASE_OUT_POINTS.into(),
        }
    }
}
