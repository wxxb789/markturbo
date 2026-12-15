//! Full-screen reading state transitions: window mode bookkeeping and
//! restoring the prior pane and sidebar state.

use nsh_core::desktop::WindowMode;

use crate::state::reading::WindowModeTransition;

use super::*;

#[test]
fn window_mode_transition_records_prior_enter_and_restore_modes() {
    let unavailable = WindowModeTransition::begin(None);
    assert_eq!(unavailable.prior, WindowMode::Normal);
    assert_eq!(unavailable.enter, WindowMode::FullScreen);
    assert_eq!(unavailable.restore, Some(WindowMode::Normal));

    let normal = WindowModeTransition::begin(Some(WindowMode::Normal));
    assert_eq!(normal.prior, WindowMode::Normal);
    assert_eq!(normal.enter, WindowMode::FullScreen);
    assert_eq!(normal.restore, Some(WindowMode::Normal));

    let maximized = WindowModeTransition::begin(Some(WindowMode::Maximized));
    assert_eq!(maximized.prior, WindowMode::Maximized);
    assert_eq!(maximized.enter, WindowMode::FullScreen);
    assert_eq!(maximized.restore, Some(WindowMode::Maximized));

    let already_full = WindowModeTransition::begin(Some(WindowMode::FullScreen));
    assert_eq!(already_full.prior, WindowMode::FullScreen);
    assert_eq!(already_full.enter, WindowMode::FullScreen);
    assert_eq!(
        already_full.restore, None,
        "an externally full-screen window is left full screen on exit"
    );
}

static OUTCOMES: std::sync::Mutex<Option<Vec<String>>> = std::sync::Mutex::new(None);

#[component]
fn ReadingStateProbe() -> impl IntoElement {
    let mut failures = Vec::new();
    for (pane, sidebar_open) in [
        (Pane::Source, true),
        (Pane::Split, true),
        (Pane::Preview, false),
        (Pane::Split, false),
    ] {
        let state = state_with_test_vault();
        state.new_document();
        let id = state.active_id().expect("the new document");
        state.set_pane(id, pane);
        state.set_sidebar_open(sidebar_open);
        let chosen_before = state.chosen_pane();

        state.enter_fullscreen_reading();
        if !state.fullscreen_reading_active() {
            failures.push(format!("{pane:?}: entering did not set fullscreen"));
        }
        if state.active_view() != View::Preview {
            failures.push(format!("{pane:?}: entering did not show Preview"));
        }
        if state.sidebar_open.get() != sidebar_open {
            failures.push(format!("{pane:?}: entering changed sidebar state"));
        }

        state.exit_fullscreen_reading();
        if state.fullscreen_reading_active() {
            failures.push(format!("{pane:?}: exiting kept fullscreen active"));
        }
        if state.active_tab().expect("tab").pane.get() != pane {
            failures.push(format!("{pane:?}: exiting did not restore pane"));
        }
        if state.sidebar_open.get() != sidebar_open {
            failures.push(format!("{pane:?}: exiting changed sidebar state"));
        }
        if state.chosen_pane() != chosen_before {
            failures.push(format!("{pane:?}: fullscreen changed pane preference"));
        }
    }

    let state = state_with_test_vault();
    state.new_document();
    let first = state.active_id().expect("first");
    state.new_document();
    let second = state.active_id().expect("second");
    state.set_pane(first, Pane::Split);
    state.set_pane(second, Pane::Source);
    state.set_active(first);
    state.enter_fullscreen_reading();
    state.set_active(second);
    state.set_active(first);
    if state.tab(first).expect("first").pane.get() != Pane::Preview
        || state.tab(second).expect("second").pane.get() != Pane::Preview
    {
        failures.push("switching tabs left a non-preview pane".to_owned());
    }
    state.exit_fullscreen_reading();
    if state.tab(first).expect("first").pane.get() != Pane::Split
        || state.tab(second).expect("second").pane.get() != Pane::Source
    {
        failures.push("switching tabs lost a prior pane".to_owned());
    }

    *OUTCOMES.lock().expect("outcomes") = Some(failures);
    view()
}

#[test]
fn entering_and_exiting_restores_each_prior_pane_and_the_sidebar() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            ReadingStateProbe,
        >()))
        .expect("start the reading state probe");
    app.first_render().expect("render the probe");
    let failures = OUTCOMES
        .lock()
        .expect("outcomes")
        .take()
        .expect("the probe ran");
    assert!(
        failures.is_empty(),
        "fullscreen state transitions: {failures:?}"
    );
}
