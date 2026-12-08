use super::*;

/// The platform's file dialog is owned by the surface's hidden window, which
/// keeps the foreground after it closes; the app must ask for the keyboard
/// back through nsh's public focus path.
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
    let presence = notices::StatusPresence::new(state.clone());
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
                    welcome::choose_folder(state)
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
                .child(text(SharedString::from("secondary"))),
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
                            .child(text(SharedString::from("secondary window")))
                    })
            },
        ))
        .child(
            view().flex_1().min_h(px(0.0)).child(
                when(
                    move || settings::is_open(&body_state),
                    move || {
                        settings::page(page_state.clone(), Language::English, presence)
                            .into_element()
                    },
                )
                .otherwise(move || document::column(column_state.clone()).into_element()),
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
        .child(text(SharedString::from("control")))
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
    crate::test_vault::reset_gates();
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-save");
    let picker_release = gate.path().join("release-picker");
    crate::test_env::set_var("MARKTURBO_TEST_SAVE_GATE", &release);
    crate::test_env::set_var("MARKTURBO_TEST_PICKER_GATE", &picker_release);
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
}

#[test]
fn the_folder_picker_returns_the_keyboard_after_it_answers() {
    let _serial = crate::test_env::lock();
    crate::test_vault::reset_gates();
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-folder");
    crate::test_env::set_var("MARKTURBO_TEST_PICKER_GATE", &release);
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
}

#[test]
fn the_export_picker_returns_the_keyboard_after_it_answers() {
    let _serial = crate::test_env::lock();
    crate::test_vault::reset_gates();
    let gate = tempfile::tempdir().expect("a gate dir");
    let release = gate.path().join("release-export");
    crate::test_env::set_var("MARKTURBO_TEST_PICKER_GATE", &release);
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
}
