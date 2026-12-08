use super::*;
use crate::state::Pane;

use nsh_engine::{EngineConfig, Points, Root};
use nsh_testing::Headless;

mod controls_and_hover;
mod menu_motion_and_focus;

#[component]
pub(super) fn ReviewProbe() -> impl IntoElement {
    title_row(AppState::new(), Language::English)
}

#[component]
pub(super) fn WelcomeMenuProbe() -> impl IntoElement {
    shell::shell(AppState::new(), Language::English, tokens::Layout::Wide)
}

#[component]
pub(super) fn PaneMenuProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active_tab().expect("the untitled tab");
    state.set_pane(tab.id, Pane::Source);
    title_row(state, Language::English)
}

pub(super) fn manual_app(root: Root) -> Headless {
    let mut engine = EngineConfig::new(root);
    engine.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(engine).expect("start the headless app");
    app.set_viewport(nsh_core::Size::new(Points(600.0), Points(400.0)))
        .expect("set the viewport");
    app
}
