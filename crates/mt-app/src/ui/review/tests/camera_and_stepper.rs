use super::*;

#[component]
fn StaleColumnProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    observe(&state, session());
    load_result(state.clone());
    let ready_state = state.clone();
    let stale_state = state.clone();
    view()
        .test_id("stale-column")
        .w(px(400.0))
        .h(px(200.0))
        .child(when(
            move || ready_state.review_view.get().is_some(),
            || view().test_id("stale-column-loaded").w(px(1.0)).h(px(1.0)),
        ))
        .child(
            view()
                .test_id("column-go-stale")
                .w(px(16.0))
                .h(px(16.0))
                .on_press(move || {
                    let mut view = stale_state
                        .review_view
                        .get_untracked()
                        .expect("a result to drain");
                    view.stale = true;
                    stale_state.review_view.set(Some(view));
                }),
        )
}

#[test]
fn a_stale_edit_wakes_the_settled_columns_clock_at_once() {
    use crate::ui::motion::{COOL_MS, IGNITE_MS};
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<StaleColumnProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the column probe");
    app.wait_for("id:stale-column-loaded")
        .expect("the probe result loads");
    // The arrival settles: the clock is now watching on HEAT_WATCH_MS.
    app.run_for(std::time::Duration::from_millis(
        (IGNITE_MS + COOL_MS) as u64 + 100,
    ))
    .expect("the arrival settles");
    let before = crate::test_vault::glow_ticks();
    app.press("id:column-go-stale")
        .expect("the source moves on");
    // 40ms is inside the watch step and past a moving step: only a clock
    // that rescheduled on the edit repaints this frame.
    app.run_for(std::time::Duration::from_millis(40))
        .expect("the drain's first step");
    let after = crate::test_vault::glow_ticks();
    assert!(
        after > before,
        "the column woke on the stale edit (ticks {before} -> {after})"
    );
}

/// A live review and one control that steps through findings exactly as
/// `J` does; what it asks the column's camera for is on screen.
#[component]
fn StepProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    load_result(state.clone());
    let session = session();
    let step_state = state.clone();
    view()
        .test_id("camera-probe")
        .flex_col()
        .w(px(400.0))
        .h(px(200.0))
        .child(camera_tab(&state))
        .child(camera_request(&state))
        .child(
            view()
                .test_id("camera-step")
                .w_full()
                .h(px(24.0))
                .on_press(move || step_finding(&step_state, session, 1)),
        )
}

#[component]
fn KeyboardCameraProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    load_result(state.clone());
    keys(&state, session());
    let blur_state = state.clone();
    view()
        .test_id("keyboard-camera-probe")
        .flex_col()
        .w(px(760.0))
        .h(px(700.0))
        .child(camera_tab(&state))
        .child(camera_request(&state))
        .child(
            view()
                .test_id("camera-blur")
                .focusable(false)
                .on_press(move |_: &PressEvent| blur_state.blur_source_editor())
                .child(prims::rest("Blur the editor")),
        )
        .child(crate::ui::document::column(state))
}

/// A review that arrives through the field's own result watcher, so the
/// camera request comes from the arrival path itself.
#[component]
fn ArrivalProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    observe(&state, session());
    let loaded_state = state.clone();
    effect(move || {
        if loaded_state.review_view.get_untracked().is_some() {
            return;
        }
        let Some(tab) = loaded_state.active_tab() else {
            return;
        };
        loaded_state.review_view.set(Some(camera_view(tab.id)));
    });
    let marker_state = state.clone();
    view()
        .test_id("camera-arrival-probe")
        .flex_col()
        .w(px(400.0))
        .h(px(200.0))
        .child(camera_tab(&state))
        .child(camera_request(&state))
        .child(when(
            move || marker_state.active_tab().is_some(),
            || view().test_id("camera-loaded").w(px(1.0)).h(px(1.0)),
        ))
}

/// `J`/`K` (and the stepper) ask the column's camera for the stepped
/// finding's anchored start line, of the reviewed tab.
#[test]
fn stepping_asks_the_camera_for_the_findings_line() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<StepProbe>()))
        .expect("start the probe");
    app.wait_for("id:camera-step").expect("the probe renders");
    wait_for_text(&mut app, "camera-tab", "the fixture's tab lands", |tab| {
        !tab.is_empty()
    });

    let tab = text_of(&app, "camera-tab");
    assert!(!tab.is_empty(), "the fixture's tab must be open");
    app.press("id:camera-step").expect("step to the first");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:0"),
        "the first step must level the first finding's line"
    );
    app.press("id:camera-step").expect("step to the second");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:1"),
        "the step must level the stepped finding's own line"
    );
}

#[test]
fn keyboard_finding_step_levels_the_line_on_the_next_frame() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeyboardCameraProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the probe");
    app.set_environment("motion enabled", |env| env.reduce_motion = false)
        .expect("enable motion");
    app.wait_for("label:Markdown source")
        .expect("the source editor renders");
    app.settle();
    // An open file takes the editor focus; J steps only while the
    // editor is not editing.
    app.press("id:camera-blur").expect("blur the editor");
    app.settle();

    let tab = text_of(&app, "camera-tab");
    let tab = (!tab.is_empty())
        .then_some(tab)
        .expect("the fixture's tab opens");
    let start = camera_level_offset(&app, "alpha");

    let frame_start = app.clock().now();
    app.press_key("j").expect("step to the first finding");
    let request = text_of(&app, "camera-request");
    let elapsed = app.clock().now().saturating_duration_since(frame_start);
    if elapsed.is_zero() {
        app.next_frame(Duration::from_millis(17))
            .expect("the key's next frame");
    }

    let elapsed = app.clock().now().saturating_duration_since(frame_start);
    let offset = camera_level_offset(&app, "alpha");
    assert!(
        start.abs() > 2.0
            && request == format!("{tab}:0")
            && elapsed <= Duration::from_millis(17)
            && offset.abs() <= tokens::TYPE_SOURCE_LINE,
        "J must level its finding within one frame; start {start}, request {request}, elapsed {elapsed:?}, offset {offset}"
    );
}

fn camera_level_offset(app: &Headless, line: &str) -> f32 {
    let nodes = app.screen().layout_nodes();
    let editor = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("source-editor"))
        .expect("the source editor is laid out")
        .bounds;
    let row = nodes
        .iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == line)
        })
        .unwrap_or_else(|| panic!("the row `{line}` is in view"))
        .bounds;
    let row_middle = row.origin.y.0 + row.size.height.0 / 2.0;
    let editor_middle = editor.origin.y.0 + editor.size.height.0 / 2.0;
    row_middle - editor_middle
}

#[test]
fn the_arrival_levels_the_first_finding() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<ArrivalProbe>(),
    ))
    .expect("start the probe");
    app.wait_for("id:camera-loaded")
        .expect("the fixture's tab lands");
    // Tab ids start at 1: a request for tab 0 is the default, none yet.
    wait_for_text(
        &mut app,
        "camera-request",
        "the result watcher runs",
        |request| !request.starts_with("0:"),
    );

    let tab = text_of(&app, "camera-tab");
    assert!(!tab.is_empty(), "the fixture's tab must be open");
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:0"),
        "the arrival must level the first finding's line"
    );
}

/// A result with a question arrives while a consent card waits: the
/// arrival must leave every focus request untouched.
#[component]
fn ConsentArrivalProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    focus_request().set(None);
    session().set(Session::default());
    state.show_bare_consent_for_test(RequestKind::Translation, "disclosure text");
    observe(&state, session());
    let loaded_state = state.clone();
    effect(move || {
        if loaded_state.review_view.get_untracked().is_some() {
            return;
        }
        let Some(tab) = loaded_state.active_tab() else {
            return;
        };
        let mut loaded = camera_view(tab.id);
        loaded.questions_detail = vec![question(ClarificationPriority::High, "Which audience?")];
        loaded_state.review_view.set(Some(loaded));
    });
    view()
        .test_id("consent-arrival-probe")
        .w(px(400.0))
        .h(px(200.0))
        .child(text(move || {
            format!("arrived: {}", session().get().view.is_some())
        }))
        .child(text(move || format!("focus: {:?}", focus_request().get())))
}

#[test]
fn an_open_consent_card_leaves_the_arrival_focus_empty() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ConsentArrivalProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:consent-arrival-probe").expect("the probe");
    app.wait_for("text:arrived: true").expect("the arrival ran");
    assert!(
        app.shows("focus: None"),
        "an open consent card took a focus request: {:?}",
        app.screen().texts()
    );
}

/// A resting review with two findings and controls that open and clear a
/// consent card: the Review step keys are inert while one waits.
#[component]
fn ConsentGatedReviewKeysProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    session().set(Session::default());
    load_result(state.clone());
    let open_state = state.clone();
    let clear_state = state.clone();
    view()
        .test_id("consent-review-keys-probe")
        .flex_col()
        .w(px(400.0))
        .h(px(200.0))
        .child(
            view()
                .test_id("probe-waiting-consent")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    open_state
                        .show_bare_consent_for_test(RequestKind::Translation, "disclosure text");
                })
                .child(prims::rest("Wait for consent")),
        )
        .child(
            view()
                .test_id("probe-consent-gone")
                .focusable(false)
                .on_press(move |_: &PressEvent| clear_state.clear_consent_for_test())
                .child(prims::rest("Drop consent")),
        )
        .child(camera_tab(&state))
        .child(camera_request(&state))
        .child(field(state.clone(), Language::English))
}

#[test]
fn review_step_keys_wait_for_a_consent_card_and_come_back() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        ConsentGatedReviewKeysProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:consent-review-keys-probe")
        .expect("the probe");
    wait_for_text(&mut app, "camera-tab", "the fixture's tab lands", |tab| {
        !tab.is_empty()
    });
    let tab = text_of(&app, "camera-tab");
    wait_for_text(&mut app, "camera-request", "the arrival level", |request| {
        request == format!("{tab}:0")
    });

    // While the card waits, two steps move nothing.
    app.press("id:probe-waiting-consent")
        .expect("wait for consent");
    app.press_key("j").expect("step under the card");
    app.press_key("j").expect("step under the card again");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:0"),
        "a step under the card moved the finding"
    );

    // The card goes: the steps move the finding again.
    app.press("id:probe-consent-gone")
        .expect("drop the consent");
    app.press_key("j").expect("step with the card gone");
    app.press_key("j").expect("step with the card gone again");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:1"),
        "the steps came back"
    );
}

/// The footer's own stepper, drawn with the fixture's two findings: what
/// each press asks the column's camera for is on screen.
#[component]
fn StepperProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(camera_fixture().to_path_buf());
    state.review_open.set(true);
    load_result(state.clone());
    view()
        .test_id("stepper-probe")
        .flex_col()
        .w(px(400.0))
        .h(px(200.0))
        .child(camera_tab(&state))
        .child(camera_request(&state))
        .child(findings_stepper(&state, session(), Language::English, 2))
}

/// The pointer walks the findings both ways and stops at either end: the
/// `kbd` plates are targets, so pressing `J`'s takes the next finding and
/// pressing `K`'s takes the previous one back.
#[test]
fn the_pointer_steps_the_findings_both_ways() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<StepperProbe>(),
    ))
    .expect("start the probe");
    app.wait_for("id:review-findings-step")
        .expect("the stepper renders");
    wait_for_text(&mut app, "camera-tab", "the fixture's tab lands", |tab| {
        !tab.is_empty()
    });

    let tab = text_of(&app, "camera-tab");
    assert!(!tab.is_empty(), "the fixture's tab must be open");
    app.press("id:review-findings-step")
        .expect("step to the first");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:0"),
        "a forward step from nothing lands on the first finding"
    );
    app.press("id:review-findings-step")
        .expect("step to the second");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:1"),
        "a forward step takes the next finding"
    );
    app.press("id:review-findings-step")
        .expect("step past the last");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:1"),
        "a forward step stops at the last finding"
    );
    app.press("id:review-findings-back")
        .expect("back to the first");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:0"),
        "the back control takes the previous finding"
    );
    app.press("id:review-findings-back")
        .expect("back past the first");
    app.settle();
    assert_eq!(
        text_of(&app, "camera-request"),
        format!("{tab}:0"),
        "the back control stops at the first finding"
    );
}
