//! The system folder picker the welcome, the title menu and the room's
//! shortcuts share. `app/welcome` draws the welcome itself.

use mt_core::settings::Language;
use nsh_core::prelude::*;

use crate::state::AppState;

/// Shows the system's folder picker and opens what the user picks; a cancel
/// opens nothing.
pub(crate) fn choose_folder(state: AppState) {
    let language = state.settings.get().language;
    let folder_state = state.clone();
    state.spawn_task(async move {
        let picked = folder_state
            .pick_with_focus(file_dialog().open_folder())
            .await;
        match picked {
            Ok(Some(path)) => folder_state.open_folder(path),
            Ok(None) => {}
            Err(why) => folder_state.notify_error(picker_failed(language, &why)),
        }
    });
}

fn picker_failed(language: Language, why: &dyn std::fmt::Display) -> String {
    match language {
        Language::English => format!("Could not open the folder dialog: {why}. Try again."),
        Language::Chinese => format!("无法打开文件夹对话框：{why}。请重试。"),
    }
}
