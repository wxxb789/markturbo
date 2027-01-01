use mt_core::settings::Language;
use nsh_core::prelude::*;

use super::view_model;

pub(super) fn register(registry: &mut Registry) {
    registry.module::<Reading>();
}

#[derive(Clone, PartialEq, JsObject)]
pub struct ReadingStrings {
    pub edit: String,
    pub edit_label: String,
    pub exit: String,
    pub exit_label: String,
}

#[module]
pub struct Reading;

#[module]
impl Reading {
    pub fn strings(_cx: &mut ModuleCx) -> Memo<ReadingStrings> {
        let state = crate::host::state();
        view_model(move || strings(state.settings.get().language))
    }

    pub fn edit(_cx: &mut ModuleCx) {
        crate::host::state().edit_from_reading();
    }

    pub fn exit(_cx: &mut ModuleCx) {
        crate::host::state().exit_fullscreen_reading();
    }
}

fn strings(language: Language) -> ReadingStrings {
    let [edit, edit_label, exit, exit_label] = match language {
        Language::English => [
            "Edit",
            "Edit this document",
            "Exit",
            "Exit full-screen reading",
        ],
        Language::Chinese => ["编辑", "编辑此文档", "退出", "退出全屏阅读"],
    };
    ReadingStrings {
        edit: edit.to_owned(),
        edit_label: edit_label.to_owned(),
        exit: exit.to_owned(),
        exit_label: exit_label.to_owned(),
    }
}
