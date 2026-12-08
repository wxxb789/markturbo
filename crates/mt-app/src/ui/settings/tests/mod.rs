use super::*;
use std::sync::{Arc, LazyLock};

use mt_core::test_support::credentials::FakeCredentialStore;

mod controls_and_validation;
mod page_lifecycle;

pub(super) static PROBE_STORE: LazyLock<Arc<FakeCredentialStore>> =
    LazyLock::new(|| Arc::new(FakeCredentialStore::new()));

pub(super) const PROBE_CHILD: &str = "MARKTURBO_SETTINGS_PROBE_CHILD";
pub(super) const SAVE_FAILURE_PROBE_CHILD: &str = "MARKTURBO_SETTINGS_SAVE_FAILURE_PROBE_CHILD";

#[component]
pub(super) fn SettingsProbe() -> impl IntoElement {
    crate::ui::fonts::register();
    let state = AppState::with_vault(mt_core::credentials::CredentialVault::with_test_store(
        PROBE_STORE.clone(),
    ));
    // Custom endpoint so environment variables are never consulted.
    state.settings.update(|settings| {
        settings.model_provider = "openai-chat".to_owned();
        settings.model_base_url = "http://127.0.0.1:11434/v1".to_owned();
    });
    view()
        .flex_1()
        .h(relative(1.0))
        .w_full()
        .flex_col()
        .bg(move || tokens::palette().room)
        .text_color(move || tokens::palette().ink)
        .font_family(FONT_UI)
        .text_size(px(TYPE_UI))
        .line_height(px(TYPE_UI_LINE))
        .child(crate::ui::shell::shell(
            state,
            Language::English,
            tokens::Layout::of(1440.0),
        ))
}
