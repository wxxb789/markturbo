use nsh_core::prelude::*;

use super::view_model;
use crate::{
    state::{AppState, drop::DropOffer},
    ui::{motion, tokens},
};

pub(super) fn register(registry: &mut Registry) {
    registry.module::<DropScreen>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct DropScreenModel {
    pub open: bool,
    pub title: String,
    pub hint: String,
}

#[derive(Clone, PartialEq, JsObject)]
pub struct DropScreenMetrics {
    pub space5: f32,
    pub type_source: f32,
    pub type_source_line: f32,
    pub enter_ms: f32,
    pub exit_ms: f32,
}

#[module]
pub struct DropScreen;

#[module]
impl DropScreen {
    pub fn metrics() -> DropScreenMetrics {
        DropScreenMetrics {
            space5: tokens::SPACE_5,
            type_source: tokens::TYPE_SOURCE,
            type_source_line: tokens::TYPE_SOURCE_LINE,
            enter_ms: motion::ENTER_MS,
            exit_ms: motion::EXIT_MS,
        }
    }

    pub fn model(_cx: &mut ModuleCx) -> Memo<DropScreenModel> {
        let state = crate::host::state();
        view_model(move || model(&state))
    }
}

fn model(state: &AppState) -> DropScreenModel {
    let language = state.settings.get().language;
    let offer = state.drop_offer.get();
    DropScreenModel {
        open: offer.is_some(),
        title: offer.map(|offer| offer.title(language)).unwrap_or_default(),
        hint: DropOffer::hint(language).to_owned(),
    }
}
