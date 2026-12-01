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
                    block_state.show_bare_consent_for_test(RequestKind::Review, "waiting");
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

/// The platform's file dialog is owned by the surface's hidden window, which
/// keeps the foreground after it closes; the app must ask for the keyboard
/// back through nsh's public focus path or every key is lost. Headless cannot
/// see the Win32 foreground, so the proof is the focus move the app makes
/// after the picker's answer: the editor was blurred (as the dialog's open
/// blurs it) and takes the keyboard again only if the app asked.
#[component]
fn PickerFocusProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    state.new_document();
    state
        .main_window
        .borrow_mut()
        .replace(nsh_core::element::desktop::current_window());
    let settings_state = state.clone();
    let save_state = state.clone();
    let export_state = state.clone();
    let folder_state = state.clone();
    let body_state = state.clone();
    let trace_state = state.clone();
    let editor_state = state.clone();
    let page_state = state.clone();
    let column_state = state.clone();
    let second = signal(false);
    let presence = crate::ui::notices::StatusPresence::new(state.clone());
    view()
        .flex_col()
        .w(px(500.0))
        .h(px(600.0))
        .child(
            view()
                .flex_row()
                .child(picker_control("picker-save-as", save_state, |state| {
                    state.save_as_active()
                }))
                .child(picker_control(
                    "picker-open-settings",
                    settings_state,
                    |state| state.open_settings(),
                ))
                .child(picker_control("picker-export", export_state, |state| {
                    state.export_usage()
                }))
                .child(picker_control("picker-folder", folder_state, |state| {
                    crate::ui::welcome::choose_folder(state)
                })),
        )
        .child(
            text(move || match trace_state.focus_last.get() {
                Some(target) => format!("focus: {target:?}"),
                None => "focus: none".to_owned(),
            })
            .test_id("picker-focus-trace"),
        )
        .child(
            text(move || format!("editor: {}", editor_state.source_editor_focused.get()))
                .test_id("picker-editor-focused"),
        )
        .child(
            view()
                .test_id("picker-open-secondary")
                .h(px(40.0))
                .w(px(120.0))
                .focusable(false)
                .on_press(move |_: &PressEvent| second.set(true))
                .child(prims_text("secondary")),
        )
        .child(when(
            move || second.get(),
            move || {
                nsh_core::element::desktop::window()
                    .id("secondary")
                    .default_size(size(px(320.0), px(240.0)))
                    .content(|| {
                        view()
                            .test_id("secondary-window")
                            .w(px(320.0))
                            .h(px(240.0))
                            .child(prims_text("secondary window"))
                    })
            },
        ))
        .child(
            view().flex_1().min_h(px(0.0)).child(
                when(
                    move || crate::ui::settings::is_open(&body_state),
                    move || {
                        crate::ui::settings::page(page_state.clone(), Language::English, presence)
                            .into_element()
                    },
                )
                .otherwise(move || {
                    crate::ui::document::column(column_state.clone()).into_element()
                }),
            ),
        )
}

/// A press that takes the keyboard away (the dialog opening does), clears the
/// app's focus trace, and runs the picker flow under test.
fn picker_control(
    id: &'static str,
    state: AppState,
    run: impl Fn(AppState) + 'static,
) -> impl IntoElement {
    view()
        .test_id(id)
        .h(px(40.0))
        .w(px(120.0))
        .focusable(false)
        .on_press(move |_: &PressEvent| {
            state.blur_source_editor();
            state.focus_last.set(None);
            run(state.clone());
        })
        .child(prims_text("control"))
}

fn picker_focus_app() -> nsh_testing::Headless {
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<PickerFocusProbe>());
    config.environment.os = nsh_core::platform::Os::Windows;
    let mut app = nsh_testing::Headless::start(config).expect("start the picker probe");
    app.set_viewport(nsh_core::Size::new(Points(500.0), Points(600.0)))
        .expect("the probe's viewport");
    app.wait_for("label:Markdown source")
        .expect("the editor mounts");
    app.wait_for("text:editor: true")
        .expect("the editor starts focused");
    app
}

fn wait_for_picker_focus_returns(app: &mut nsh_testing::Headless, expected: usize, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while crate::test_vault::picker_focus_returns() < expected {
        assert!(Instant::now() < deadline, "{what}");
        app.next_change(Duration::from_millis(25))
            .expect("pump while the picker waits");
    }
}

fn wait_for_picker_gate(app: &mut nsh_testing::Headless) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !crate::test_vault::picker_gate_reached() {
        assert!(
            Instant::now() < deadline,
            "the picker never reached its gate"
        );
        app.next_change(Duration::from_millis(25))
            .expect("pump while the picker waits");
    }
}

fn wait_for_main_window_focus(app: &mut nsh_testing::Headless) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !app
        .window_state("main")
        .expect("the main window's state")
        .expect("the main window is open")
        .focused
    {
        assert!(
            Instant::now() < deadline,
            "the picker must return the keyboard to the main window"
        );
        app.next_change(Duration::from_millis(25))
            .expect("pump while the focus batch applies");
    }
}

fn open_second_window(app: &mut nsh_testing::Headless) {
    app.press("id:picker-open-secondary")
        .expect("open a second window");
    assert!(
        !app.window_state("main")
            .expect("the main window's state")
            .expect("the main window is open")
            .focused,
        "the second window takes the focus first"
    );
    assert!(
        app.window_state("secondary")
            .expect("the second window's state")
            .expect("the second window is open")
            .focused,
        "the second window holds the focus"
    );
}

#[test]
fn save_as_returns_the_keyboard_after_the_picker_answers() {
    let _serial = crate::test_env::lock();
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-save");
    let picker_release = gate.path().join("release-picker");
    // SAFETY: nextest runs one test per process, and no other lib test asks
    // for a Save As.
    unsafe {
        std::env::set_var("MARKTURBO_TEST_SAVE_GATE", &release);
        std::env::set_var("MARKTURBO_TEST_PICKER_GATE", &picker_release);
    }
    let mut app = picker_focus_app();
    app.on_pick_save_path(None)
        .expect("answer the picker with Cancel");
    app.press("id:picker-save-as").expect("ask for Save As");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !crate::test_vault::save_gate_reached() {
        assert!(
            Instant::now() < deadline,
            "the Save As never reached its gate"
        );
        app.next_change(Duration::from_millis(25))
            .expect("pump the Save As wait");
    }
    assert!(
        app.shows("focus: none"),
        "the picker's own keyboard state: {:?}",
        app.screen().texts()
    );
    std::fs::write(&release, "go").expect("release the picker");
    wait_for_picker_gate(&mut app);
    open_second_window(&mut app);
    std::fs::write(&picker_release, "go").expect("release the focus return");
    app.wait_for("text:focus: Editor")
        .expect("the app asks for the editor after the picker answers");
    wait_for_main_window_focus(&mut app);
    app.wait_for("text:editor: true")
        .expect("the editor takes the keyboard again");
    app.press_key("x").expect("type into the returned keyboard");
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the editor"),
        Some("x"),
        "the picker's answer left the keyboard dead"
    );
    // SAFETY: same as the set above.
    unsafe {
        std::env::remove_var("MARKTURBO_TEST_SAVE_GATE");
        std::env::remove_var("MARKTURBO_TEST_PICKER_GATE");
    }
}

#[test]
fn the_folder_picker_returns_the_keyboard_after_it_answers() {
    let _serial = crate::test_env::lock();
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-folder");
    // SAFETY: nextest runs one test per process, and no other lib test opens
    // the folder picker.
    unsafe {
        std::env::set_var("MARKTURBO_TEST_PICKER_GATE", &release);
    }
    let mut app = picker_focus_app();
    app.on_pick_paths(Vec::new())
        .expect("answer the picker with Cancel");
    let before = crate::test_vault::picker_focus_returns();
    app.press("id:picker-folder")
        .expect("open the folder picker");
    wait_for_picker_gate(&mut app);
    open_second_window(&mut app);
    std::fs::write(&release, "go").expect("release the focus return");
    wait_for_picker_focus_returns(&mut app, before + 1, "the folder picker to return");
    wait_for_main_window_focus(&mut app);
    app.wait_for("text:focus: Editor")
        .expect("the editor takes the keyboard back");
    // SAFETY: same as the set above.
    unsafe {
        std::env::remove_var("MARKTURBO_TEST_PICKER_GATE");
    }
}

#[test]
fn the_export_picker_returns_the_keyboard_after_it_answers() {
    let _serial = crate::test_env::lock();
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-export");
    // SAFETY: nextest runs one test per process, and no other lib test exports
    // the usage counters.
    unsafe {
        std::env::set_var("MARKTURBO_TEST_PICKER_GATE", &release);
    }
    let mut app = picker_focus_app();
    app.on_pick_save_path(None)
        .expect("answer the picker with Cancel");
    app.press("id:picker-open-settings").expect("open settings");
    app.wait_for("id:settings-page")
        .expect("the settings page is up");
    let before = crate::test_vault::picker_focus_returns();
    app.press("id:picker-export")
        .expect("export the usage counters");
    wait_for_picker_gate(&mut app);
    open_second_window(&mut app);
    std::fs::write(&release, "go").expect("release the focus return");
    wait_for_picker_focus_returns(&mut app, before + 1, "the export picker to return");
    wait_for_main_window_focus(&mut app);
    // SAFETY: same as the set above.
    unsafe {
        std::env::remove_var("MARKTURBO_TEST_PICKER_GATE");
    }
}
