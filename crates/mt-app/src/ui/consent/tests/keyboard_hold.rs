use std::time::Duration;

use mt_core::settings::Language;
use nsh_core::keymap::Modifiers;
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless};

use super::*;
use crate::ui::test_support::press_without_settling;

#[component]
fn KeyboardHarness() -> impl IntoElement {
    let state = AppState::new();
    state.show_consent_for_test(RequestKind::Review, "disclosure text", sample_consent());
    let card_state = state.clone();
    let sends_state = state.clone();
    let reopen_state = state.clone();
    let swap_state = state.clone();
    let window = nsh_core::element::desktop::current_window();
    let hide_window = window.clone();
    let show_window = window;
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .child(
            view()
                .test_id("hold-reopen")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    reopen_state.show_consent_for_test(
                        RequestKind::Review,
                        "disclosure text",
                        sample_consent(),
                    );
                })
                .child(prims::rest("reopen")),
        )
        .child(
            view()
                .test_id("hold-swap")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    swap_state.set_consent_manifest_for_test(sample_consent_without_context());
                })
                .child(prims::rest("swap")),
        )
        .child(
            view()
                .test_id("hold-hide-window")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    hide_window.hide();
                    let show = show_window.clone();
                    set_timeout(Duration::from_millis(500), move || {
                        show.show();
                        show.focus();
                    });
                })
                .child(prims::rest("hide window")),
        )
        .child(when(
            move || is_open(&state),
            move || card(card_state.clone(), Language::English),
        ))
        .child(
            text(move || {
                format!(
                    "sends: {}",
                    sends_state.status_generation.latest_tracked().value()
                )
            })
            .test_id("hold-sends"),
        )
        .child(text(move || {
            let trace = global::<FocusTrace>();
            SharedString::from(format!("focus order: {:?}", trace.get().0))
        }))
}

fn start_keyboard_harness() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<KeyboardHarness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    config.environment.os = nsh_core::element::Os::Linux;
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(800.0)))
        .expect("viewport");
    app.wait_for("id:consent-card").expect("the card");
    app.wait_until("the card's focus", Duration::from_secs(5), |screen| {
        screen.matches("text:focus order: [Card]") == Ok(true)
    })
    .expect("the card takes the keyboard focus");
    app
}

#[test]
fn a_keyboard_tap_alone_sends_nothing_and_cancels() {
    let mut app = start_harness();
    app.press_key("space").expect("space");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the card closed, cancelled");
    assert!(!app.shows("Sent"), "a tap authorizes nothing");
}

#[test]
fn two_enter_taps_send_nothing_and_cancel() {
    let mut app = start_harness();
    app.press_key("enter").expect("enter");
    app.press_key("enter").expect("enter again");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("the first press cancelled the card");
    assert!(!app.shows("Sent"), "nothing was sent");
}

#[test]
fn the_keyboard_charges_only_the_focused_hold_control() {
    let mut app = start_harness();
    app.set_environment("a platform that focuses views", |env| {
        env.os = nsh_core::element::Os::Linux;
    })
    .expect("the environment");
    for _ in 0..3 {
        app.press_key("tab").expect("tab");
    }
    app.press_key("space").expect("space");
    app.wait_for("text:Nothing was sent.")
        .expect("the focused control charged and cooled");
    assert!(app.shows("Send for review?"), "the card stayed up");
    assert!(!app.shows("Sent"), "a tap authorizes nothing");
}

#[test]
fn ctrl_enter_charges_the_focused_card_and_an_early_release_sends_nothing() {
    let mut app = start_harness();
    app.press_key("ctrl+enter").expect("ctrl+enter");
    assert!(
        app.shows("Nothing was sent."),
        "the charge started and the early release says so"
    );
    assert!(app.shows("Send for review?"), "the card stayed up");
    app.wait(Duration::from_millis(1_200))
        .expect("past the charge");
    assert!(!app.shows("Sent"), "an early release authorizes nothing");
}

#[test]
fn the_card_holds_focus_when_it_opens() {
    let mut app = start_keyboard_harness();
    app.wait_until("the card's focus", Duration::from_secs(5), |screen| {
        screen.matches("text:focus order: [Card]") == Ok(true)
    })
    .expect("the card takes the keyboard focus as it opens");
}

#[test]
fn a_short_keyboard_press_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(100)).expect("held");
    key_up(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("past the charge");
    assert_eq!(send_count(&app), 0, "a tap authorizes nothing");
    assert!(app.shows("Send for review?"), "the card stayed up");
}

#[test]
fn a_continuous_keyboard_hold_sends_exactly_once() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("the full charge");
    assert_eq!(send_count(&app), 1, "the full hold sent once");
    key_up(&mut app, "Enter", ctrl_enter());
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000)).expect("again");
    assert_eq!(send_count(&app), 1, "the spent hold never sends again");
}

#[test]
fn a_keyup_at_550_ms_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(550)).expect("held");
    key_up(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(500))
        .expect("past 900 ms");
    assert_eq!(send_count(&app), 0, "the release cancelled the hold");
}

#[test]
fn a_keyup_before_the_deadline_resets_the_charge_at_once() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(548)).expect("held");
    key_up(&mut app, "Enter", ctrl_enter());
    assert!(
        app.shows("Nothing was sent."),
        "the release reset the charge before the deadline: {:?}",
        app.screen().texts()
    );
    app.run_for(Duration::from_millis(400))
        .expect("past the first charge's 900 ms");
    assert_eq!(send_count(&app), 0, "nothing was sent");
}

#[test]
fn ctrl_released_and_pressed_again_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(548)).expect("to 548 ms");
    dispatch_key(&mut app, "Control", false, Modifiers::default(), false);
    app.run_for(Duration::from_millis(8)).expect("to 556 ms");
    dispatch_key(&mut app, "Control", true, Modifiers::default(), false);
    app.run_for(Duration::from_millis(400))
        .expect("past the first hold's 900 ms");
    assert_eq!(
        send_count(&app),
        0,
        "a broken hold cannot authorize at its old deadline"
    );
}

#[test]
fn a_fresh_enter_repress_restarts_the_charge_from_zero() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(600)).expect("to 600 ms");
    key_up(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(50)).expect("a beat");
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(400))
        .expect("past the first hold's 900 ms");
    assert_eq!(send_count(&app), 0, "the old hold never authorized");
    app.run_for(Duration::from_millis(600))
        .expect("the second hold's full charge");
    assert_eq!(send_count(&app), 1, "the new hold starts from zero");
}

#[test]
fn an_opening_press_repeat_never_arms_the_card() {
    let mut app = start_keyboard_harness();
    dispatch_key(&mut app, "Enter", true, ctrl_enter(), true);
    app.run_for(Duration::from_millis(1_000))
        .expect("a long opening hold");
    assert_eq!(send_count(&app), 0, "a repeat never arms the card");
    key_up(&mut app, "Enter", ctrl_enter());
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("the fresh hold");
    assert_eq!(
        send_count(&app),
        1,
        "the fresh press after the release charges"
    );
}

#[test]
fn blur_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(400)).expect("held");
    dispatch_blur(&mut app);
    app.run_for(Duration::from_millis(600))
        .expect("past 900 ms");
    assert_eq!(send_count(&app), 0, "a blurred card sends nothing");
}

#[test]
fn releasing_command_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", cmd_enter());
    app.run_for(Duration::from_millis(400)).expect("held");
    key_up(&mut app, "MetaLeft", Modifiers::default());
    app.run_for(Duration::from_millis(600))
        .expect("past 900 ms");
    assert_eq!(
        send_count(&app),
        0,
        "releasing Command ended the hold; Enter alone sends nothing"
    );
    key_up(&mut app, "Enter", cmd_enter());
    key_down(&mut app, "Enter", cmd_enter());
    app.run_for(Duration::from_millis(1_000)).expect("again");
    assert_eq!(send_count(&app), 1, "a fresh hold sends once");
}

#[test]
fn window_key_focus_loss_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(300)).expect("held");
    press_without_settling(&app, "id:hold-hide-window");
    app.run_for(Duration::from_millis(1_000))
        .expect("past 900 ms");
    assert_eq!(
        send_count(&app),
        0,
        "a window without the key focus sends nothing"
    );
    key_up(&mut app, "Enter", ctrl_enter());
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("the fresh hold");
    assert_eq!(send_count(&app), 1, "the card works again with the focus");
}

#[test]
fn tab_cycles_the_focus_inside_the_card() {
    let mut app = start_keyboard_harness();
    app.press_key("tab").expect("tab");
    app.wait_until("the scope switch", Duration::from_secs(5), |screen| {
        screen.matches("text:focus order: [Card, Scope]") == Ok(true)
    })
    .expect("Tab reached the scope switch, not the window");
    for _ in 0..2 {
        app.press_key("tab").expect("tab");
    }
    app.wait_until("Send", Duration::from_secs(5), |screen| {
        screen.matches("text:focus order: [Scope, Cancel, Hold]") == Ok(true)
    })
    .expect("Tab reached Send");
    app.press_key("tab").expect("tab from Send");
    app.wait_until("a wrapped card control", Duration::from_secs(5), |screen| {
        screen.matches("text:focus order: [Cancel, Hold, Scope]") == Ok(true)
    })
    .expect("Tab wrapped inside the card");
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000)).expect("the hold");
    assert_eq!(send_count(&app), 1, "the card still owns Ctrl+Enter");
}

#[test]
fn window_deactivation_mid_hold_sends_nothing() {
    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(300)).expect("held");
    app.set_environment("the window lost the foreground", |env| {
        env.lifecycle = nsh_core::platform::Lifecycle::Inactive;
    })
    .expect("deactivation");
    app.run_for(Duration::from_millis(700))
        .expect("past 900 ms");
    assert_eq!(send_count(&app), 0, "a deactivated window sends nothing");
    app.set_environment("the window is foreground again", |env| {
        env.lifecycle = nsh_core::platform::Lifecycle::Active;
    })
    .expect("activation");
    key_up(&mut app, "Enter", ctrl_enter());
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(1_000))
        .expect("the fresh hold");
    assert_eq!(send_count(&app), 1, "the card works again in front");
}

#[test]
fn a_pointer_press_during_a_keyboard_hold_sends_nothing() {
    use nsh_core::geometry::point;

    let mut app = start_keyboard_harness();
    key_down(&mut app, "Enter", ctrl_enter());
    app.run_for(Duration::from_millis(600)).expect("to 600 ms");
    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("pointer press at 600 ms");
    app.run_for(Duration::from_millis(300))
        .expect("past the keyboard hold's 900 ms");
    assert_eq!(
        send_count(&app),
        0,
        "the old timer cannot authorize a new path"
    );
    app.run_for(Duration::from_millis(600))
        .expect("the pointer's full charge");
    assert_eq!(send_count(&app), 1, "the pointer hold completed once");
    app.drop_held().expect("release the pointer");
}

#[test]
fn two_short_enter_presses_on_send_send_nothing() {
    let mut app = start_keyboard_harness();
    for _ in 0..3 {
        app.press_key("tab").expect("tab to Send");
    }
    key_down(&mut app, "Enter", Modifiers::default());
    app.run_for(Duration::from_millis(500)).expect("to 500 ms");
    key_up(&mut app, "Enter", Modifiers::default());
    key_down(&mut app, "Enter", Modifiers::default());
    app.run_for(Duration::from_millis(400))
        .expect("past the first press's 900 ms");
    assert_eq!(
        send_count(&app),
        0,
        "two short presses never add up to one hold"
    );
}

#[test]
fn space_on_the_focused_send_charges_and_its_release_cancels() {
    let mut app = start_keyboard_harness();
    for _ in 0..3 {
        app.press_key("tab").expect("tab to Send");
    }
    key_down(&mut app, " ", Modifiers::default());
    app.run_for(Duration::from_millis(500)).expect("held");
    key_up(&mut app, " ", Modifiers::default());
    app.run_for(Duration::from_millis(500))
        .expect("past 900 ms");
    assert_eq!(send_count(&app), 0, "a released Space sends nothing");
    key_down(&mut app, " ", Modifiers::default());
    app.run_for(Duration::from_millis(1_000))
        .expect("the full charge");
    assert_eq!(send_count(&app), 1, "a full Space hold sends once");
}

#[test]
fn pointer_split_presses_send_nothing() {
    use nsh_core::geometry::point;

    let mut app = start_harness();
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("reduced motion");
    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("down for 500 ms");
    app.run_for(Duration::from_millis(500)).expect("500 ms");
    app.drop_held().expect("up");
    app.run_for(Duration::from_millis(20)).expect("a beat");
    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("down again for 500 ms");
    app.run_for(Duration::from_millis(500)).expect("500 ms");
    app.drop_held().expect("up");
    app.run_for(Duration::from_millis(800))
        .expect("past both charges");
    assert!(!app.shows("Sent"), "split presses never add up");
}
