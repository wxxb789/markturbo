//! The room's Escape stack: one layer closes per press, top first.

use super::*;

static LAYER_ORDER: std::sync::Mutex<Option<(bool, bool, bool, bool)>> =
    std::sync::Mutex::new(None);

#[component]
fn LayerOrderProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active_tab().expect("the document");
    // A Review result on screen and the narrow sidebar overlay above it.
    state.review_view.set(Some(ReviewView {
        tab_id: Some(tab.id),
        ..ReviewView::default()
    }));
    state.review_open.set(true);
    state.sidebar_overlay.set(true);
    let overlay_open = state.sidebar_overlay.get();
    // The first Escape closes the overlay, not the Review field under it.
    let closed_one = state.escape_top_layer();
    let overlay_first = !state.sidebar_overlay.get() && state.review_open.get();
    // The second closes the Review field itself.
    let closed_two = state.escape_top_layer();
    let review_closed = !state.review_open.get();
    *LAYER_ORDER.lock().expect("the outcome") = Some((
        overlay_open,
        closed_one == Some(ClosedLayer::Sidebar) && overlay_first,
        closed_two == Some(ClosedLayer::Review),
        review_closed && state.review_view.get().is_some(),
    ));
    view()
}

#[test]
fn escape_closes_one_layer_top_first_including_the_review_field() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            LayerOrderProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (overlay_open, overlay_first, closed_two, review_kept) = LAYER_ORDER
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(overlay_open, "the overlay started up");
    assert!(
        overlay_first,
        "the first Escape closed the overlay and left the review under it"
    );
    assert!(closed_two, "the second Escape closed a layer");
    assert!(
        review_kept,
        "the second Escape closed the review's field, not its result"
    );
}

static AGENT_BAR_LAYER: std::sync::Mutex<Option<(bool, bool)>> = std::sync::Mutex::new(None);

#[component]
fn AgentBarLayerProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    state.open_agent_edit();
    state.review_open.set(true);
    let closed = state.escape_top_layer();
    *AGENT_BAR_LAYER.lock().expect("the outcome") = Some((
        closed == Some(ClosedLayer::AgentEdit),
        !state.agent_edit_bar_open.get() && state.review_open.get(),
    ));
    view()
}

#[test]
fn escape_closes_the_inline_agent_bar_before_the_review_field() {
    let mut app =
        nsh_testing::Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
            AgentBarLayerProbe,
        >()))
        .expect("start the probe");
    app.first_render().expect("render the probe");
    let (closed_agent, review_kept) = AGENT_BAR_LAYER
        .lock()
        .expect("the outcome")
        .take()
        .expect("the probe ran");
    assert!(closed_agent, "the top field closed");
    assert!(review_kept, "the Review field under it stayed open");
}
