use super::*;

/// A probe with no source editor mounted: the focus round-trip must reach
/// the document view standing in for it, and an open consent card must
/// refuse to put the focus behind it.
#[component]
fn DocumentViewFocusProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    let reference = element_ref();
    state.attach_document_view(tab.id, reference);
    let focused = signal(false);
    let focus_state = focused;
    let press_state = state.clone();
    let block_state = state.clone();
    let block_view = reference;
    view()
        .flex_col()
        .w(px(400.0))
        .h(px(300.0))
        .child(
            view()
                .test_id("document-view")
                .element_ref(&reference)
                .focusable(true)
                .on_focus(move || focus_state.set(true))
                .on_blur(move || focus_state.set(false))
                .child(prims_text("document")),
        )
        .child(
            view()
                .test_id("document-view-focus")
                .focusable(false)
                .on_press(move |_: &PressEvent| press_state.focus_editor())
                .child(prims_text("focus")),
        )
        .child(
            view()
                .test_id("document-view-block")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    block_state
                        .review_consent
                        .set(Some(SharedString::from("waiting")));
                    block_view.blur();
                    block_state.focus_editor();
                })
                .child(prims_text("block")),
        )
        .child(text(move || format!("focused: {}", focused.get())).test_id("document-view-state"))
}

fn prims_text(label: &'static str) -> impl IntoElement {
    text(SharedString::from(label))
}

#[test]
fn focus_round_trips_to_the_document_view_and_refuses_behind_a_card() {
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<DocumentViewFocusProbe>());
    // A platform that gives ordinary views the keyboard focus, as the
    // Windows host does.
    config.environment.os = nsh_core::platform::Os::Linux;
    let mut app = nsh_testing::Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(400.0), Points(300.0)))
        .expect("viewport");
    app.wait_for("id:document-view-focus")
        .expect("the probe renders");
    app.press("id:document-view-focus")
        .expect("return the focus");
    app.wait_for("text:focused: true")
        .expect("the document view took the focus");

    // With a consent waiting, the same round-trip must not put the
    // keyboard behind the card.
    app.press("id:document-view-block")
        .expect("try to return the focus behind the card");
    app.wait_for("text:focused: false")
        .expect("the document view stayed out of the card's way");
}

#[component]
fn LateEditorFocusProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    // new_document requests focus before its source view can mount.
    state.new_document();
    let mounted = signal(false);
    view()
        .flex_col()
        .w(px(500.0))
        .h(px(400.0))
        .child(
            view()
                .test_id("mount-late-editor")
                .h(px(40.0))
                .w_full()
                .focusable(false)
                .on_press(move || mounted.set(true)),
        )
        .child(when(
            move || mounted.get(),
            move || crate::ui::document::column(state.clone()),
        ))
}

#[test]
fn a_source_editor_that_mounts_after_the_retry_budget_takes_requested_focus() {
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LateEditorFocusProbe>());
    config.clock = nsh_core::time::Clock::manual(SystemTime::UNIX_EPOCH);
    config.environment.os = nsh_core::platform::Os::Windows;
    let mut app = nsh_testing::Headless::start(config).expect("start the late-mount probe");
    app.wait_for("id:mount-late-editor")
        .expect("the editor is still gated");
    app.run_for(Duration::from_millis(
        32 * (u64::from(AppState::FOCUS_RETRY_FRAMES) + 2),
    ))
    .expect("let the frame retries expire before the mount");
    assert!(!app.screen().matches("id:source-editor").unwrap());

    app.press("id:mount-late-editor")
        .expect("release the mount, without focusing a control");
    let editor = "label:Markdown source";
    app.wait_for(editor).expect("the editor is mounted");
    app.press_key("x")
        .expect("type without clicking the editor");
    assert_eq!(
        app.screen()
            .input_text(editor)
            .expect("read the mounted editor")
            .as_deref(),
        Some("x"),
        "the late mount must take the keyboard after frame retries expire"
    );
}
