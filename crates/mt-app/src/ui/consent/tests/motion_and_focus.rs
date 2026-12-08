use std::sync::{Arc, Mutex};
use std::time::Duration;

use mt_core::settings::Language;
use nsh_core::keymap::Modifiers;
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless};

use super::*;
use crate::ui::test_support::press_without_settling;

#[component]
fn ReducedMotionHarness() -> impl IntoElement {
    let state = AppState::new();
    let open_state = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .child(prims::quiet_action("reduced-open", "Open", move || {
            open_state.show_consent_for_test(
                RequestKind::Review,
                "disclosure text",
                sample_consent(),
            );
        }))
        .child(crate::ui::shell::overlay_layer(state, Language::English))
}

#[component]
fn SentFadeHarness() -> impl IntoElement {
    let state = AppState::new();
    let open_state = state.clone();
    let clear_state = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .child(prims::quiet_action("sent-fade-open", "Open", move || {
            open_state.show_consent_for_test(
                RequestKind::Review,
                "disclosure text",
                sample_consent(),
            );
        }))
        .child(
            view()
                .test_id("sent-fade-clear")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    clear_state.clear_consent_for_test();
                })
                .child(prims::rest("clear")),
        )
        .child(crate::ui::shell::overlay_layer(state, Language::English))
}

#[test]
fn reduced_motion_keeps_transforms_out_of_the_card_subtree() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<ReducedMotionHarness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(800.0)))
        .expect("viewport");
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("the environment");
    let binding_events = Arc::new(Mutex::new(Vec::<(
        nsh_core::NodeId,
        Vec<nsh_core::animation::AnimationProp>,
    )>::new()));
    app.observe({
        let binding_events = binding_events.clone();
        move |_, batch| {
            for item in &batch.items {
                if let nsh_core::MountItem::AnimationBindings { id, bindings } = item {
                    binding_events.lock().expect("lock the test record").push((
                        *id,
                        bindings.iter().map(|(property, _)| *property).collect(),
                    ));
                }
            }
        }
    });
    app.press("id:reduced-open").expect("open consent");
    app.wait_for("id:consent-card").expect("the consent card");
    let motion_card = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("consent-motion-card"))
        .expect("the consent motion card")
        .id;
    use nsh_core::geometry::point;
    app.drag_and_hold(
        "id:consent-send",
        point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("start the hold");
    app.drop_held().expect("release the hold");
    app.settle();

    let layout_nodes = app.screen().layout_nodes();
    let card_nodes: Vec<_> = layout_nodes
        .iter()
        .filter(|node| {
            let mut current = node.id;
            loop {
                if current == motion_card {
                    return true;
                }
                let Some(parent) = layout_nodes
                    .iter()
                    .find(|candidate| candidate.id == current)
                    .map(|candidate| candidate.parent)
                else {
                    return false;
                };
                if parent == current {
                    return false;
                }
                current = parent;
            }
        })
        .map(|node| node.id)
        .collect();
    let binding_events = binding_events.lock().expect("lock the test record");
    let card_bindings: Vec<_> = binding_events
        .iter()
        .filter(|(id, _)| card_nodes.contains(id))
        .collect();
    assert!(
        card_bindings
            .iter()
            .any(|(_, properties)| !properties.is_empty()),
        "the card subtree has recorded animation bindings"
    );
    assert!(
        card_bindings.iter().all(|(_, properties)| {
            properties.iter().all(|property| {
                !matches!(property, nsh_core::animation::AnimationProp::Transform(_))
            })
        }),
        "no animated binding in the reduced-motion card subtree uses a transform"
    );
}

#[test]
fn the_consent_charge_stays_full_through_the_sent_fade() {
    use nsh_core::{
        MountItem,
        animation::{AnimationProp, Animator},
    };

    let mut config = EngineConfig::new(nsh_testing::windowed_root::<SentFadeHarness>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(800.0)))
        .expect("viewport");
    app.wait_for("id:sent-fade-open").expect("the harness");
    let batches = Arc::new(Mutex::new(Vec::<MountItem>::new()));
    app.observe({
        let batches = batches.clone();
        move |_, batch| {
            batches
                .lock()
                .expect("lock the batch record")
                .extend(batch.items.iter().cloned());
        }
    });

    app.press("id:sent-fade-open").expect("open the consent");
    app.wait_for("id:consent-card").expect("the card");
    hold_send(&mut app);
    assert!(app.shows("Sent"), "the hold authorized the send");

    let filament = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some("consent-filament"))
        .expect("the charge bar")
        .id;
    let heat = {
        let batches = batches.lock().expect("lock the batch record");
        batches
            .iter()
            .find_map(|item| match item {
                MountItem::AnimationBindings { id, bindings } if *id == filament => {
                    bindings.iter().find_map(|(property, node)| {
                        matches!(
                            property,
                            AnimationProp::Transform(_) | AnimationProp::Opacity
                        )
                        .then_some(*node)
                    })
                }
                _ => None,
            })
            .expect("the charge bar's charge binding")
    };

    press_without_settling(&app, "id:sent-fade-clear");
    app.catch_up();
    assert_eq!(
        app.screen().matches("id:consent-motion-card"),
        Ok(true),
        "the card is still up for its exit fade"
    );
    assert!(app.shows("Sent"), "the fade still reads sent");

    let mut animator = Animator::default();
    {
        let batches = batches.lock().expect("lock the batch record");
        for item in batches.iter() {
            animator.apply(item);
        }
    }
    assert_eq!(
        animator.value(heat),
        1.0,
        "the charge bar stays full until the card unmounts"
    );
}

#[test]
fn reduced_motion_steps_the_hold_and_still_sends() {
    let mut app = start_harness();
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("the environment");
    hold_send(&mut app);
    assert!(
        app.wait_for("text:Sending").is_ok(),
        "a full hold authorized one send"
    );
}

#[test]
fn reduced_motion_changes_during_a_hold_keep_progress_and_focus() {
    let mut app = start_harness();
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("reduced motion");
    app.set_environment("a platform that focuses views", |env| {
        env.os = nsh_core::element::Os::Linux;
    })
    .expect("the environment");
    for _ in 0..3 {
        app.press_key("tab").expect("tab");
    }
    assert!(
        app.shows("focus order: [Scope, Cancel, Hold]"),
        "the three Tab stops were {:?}",
        app.screen().texts()
    );
    dispatch_key(&mut app, " ", true, Modifiers::default(), false);
    app.wait(Duration::from_millis(350))
        .expect("the first third of the hold");
    assert!(app.shows("1/3"), "the hold reached its first third");

    app.set_environment("motion enabled", |env| env.reduce_motion = false)
        .expect("enable motion");
    let progress_kept = app.shows("1/3");
    dispatch_key(&mut app, " ", true, Modifiers::default(), true);
    let focus_kept = app.shows("1/3");
    assert!(
        progress_kept && focus_kept,
        "progress kept: {progress_kept}; hold kept focus: {focus_kept}"
    );
    key_up(&mut app, " ", Modifiers::default());
    assert!(!app.shows("Sent"), "the released hold sent nothing");
}

#[test]
fn a_theme_switch_keeps_consent_hold_progress_and_focus() {
    use nsh_core::platform::ColorScheme;

    let mut app = start_harness();
    app.set_environment("a platform that focuses views", |env| {
        env.os = nsh_core::element::Os::Linux;
    })
    .expect("the environment");
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("reduced motion");
    app.set_environment("light appearance", |env| {
        env.color_scheme = ColorScheme::Light;
    })
    .expect("light appearance");

    for _ in 0..3 {
        app.press_key("tab").expect("tab");
    }
    dispatch_key(&mut app, " ", true, Modifiers::default(), false);
    app.wait(Duration::from_millis(350))
        .expect("the first third of the hold");
    let progress_before = app.shows("1/3");

    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("dark appearance");
    let progress_kept = app.shows("1/3");
    dispatch_key(&mut app, " ", true, Modifiers::default(), true);
    let hold_responds = app.shows("1/3");

    assert!(
        progress_before && progress_kept && hold_responds,
        "charged before theme change: {progress_before}; charge kept: {progress_kept}; hold responds: {hold_responds}"
    );
    key_up(&mut app, " ", Modifiers::default());
    assert!(!app.shows("Sent"), "the released hold sent nothing");
}

#[component]
fn BackgroundFocusHarness() -> impl IntoElement {
    let state = AppState::new();
    let open_state = state.clone();
    let card_state = state.clone();
    let presses = signal(0);
    let background_focused = signal(false);
    let background = element_ref();
    effect(move || on_key_with("f6", KeyOptions::default(), move |_| background.focus()));
    let capture_state = state.clone();
    view()
        .capture_keys(move || {
            if is_open(&capture_state) {
                key_capture()
            } else {
                KeyCapture::None
            }
        })
        .child(
            view()
                .test_id("open-consent")
                .element_ref(&background)
                .on_focus(move || background_focused.set(true))
                .on_blur(move || background_focused.set(false))
                .on_press(move |_: &PressEvent| {
                    presses.update(|count| *count += 1);
                    open_state.show_consent_for_test(
                        RequestKind::Review,
                        "disclosure text",
                        sample_consent(),
                    );
                })
                .child(prims::rest("Open consent")),
        )
        .child(text(move || {
            format!("Background presses: {}", presses.get())
        }))
        .child(when(
            move || background_focused.get(),
            || text("Background focused"),
        ))
        .child(when(
            move || is_open(&state),
            move || card(card_state.clone(), Language::English),
        ))
}

fn shifted_key_keeps_consent_open_without_pressing_the_background(key: &str) {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<BackgroundFocusHarness>());
    config.environment.os = nsh_core::platform::Os::Linux;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    let mut app = Headless::start(config).expect("start the harness");
    app.wait_for("id:open-consent").expect("background control");
    app.press("id:open-consent").expect("open consent");
    app.wait_for("id:consent-card").expect("the card");
    app.press_key("f6").expect("focus the background control");
    assert!(app.shows("Background focused"), "background has focus");
    assert!(app.shows("Background presses: 1"));

    app.press_key(key).expect("press the shifted key");
    assert!(
        app.shows("Background presses: 1"),
        "{key} pressed the background"
    );
    assert_eq!(
        app.screen().matches("id:consent-card"),
        Ok(true),
        "{key} closed the card"
    );
    assert!(!app.shows("Sent"), "nothing was sent");
}

#[test]
fn shift_enter_is_consumed_with_background_focus() {
    shifted_key_keeps_consent_open_without_pressing_the_background("shift+enter");
}

#[test]
fn shift_space_is_consumed_with_background_focus() {
    shifted_key_keeps_consent_open_without_pressing_the_background("shift+space");
}

#[test]
fn shifted_keys_do_not_charge_the_focused_hold_control() {
    let mut app = start_harness();
    app.set_environment("a platform that focuses views", |env| {
        env.os = nsh_core::element::Os::Linux;
    })
    .expect("the environment");
    for _ in 0..3 {
        app.press_key("tab").expect("tab to the hold control");
    }

    for key in ["shift+enter", "shift+space"] {
        app.press_key(key).expect("press the shifted key");
        assert!(app.shows("Hold to send"), "{key} changed the hold");
        assert!(!app.shows("Nothing was sent."), "{key} started charging");
    }

    app.press_key("space").expect("charge with bare Space");
    app.wait_for("text:Nothing was sent.")
        .expect("the focused control charged and cooled");
}

#[test]
fn a_rebuilt_body_drops_the_focus_that_went_with_it() {
    let mut app = start_harness();
    app.set_environment("a platform that focuses views", |env| {
        env.os = nsh_core::element::Os::Linux;
    })
    .expect("the environment");
    for _ in 0..3 {
        app.press_key("tab").expect("tab");
    }
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(900.0)))
        .expect("resize, which rebuilds the body");
    app.press_key("enter").expect("enter");
    app.wait_for_gone("id:consent-card", Duration::from_secs(2))
        .expect("Enter cancelled: the stale focus was dropped");
    assert!(!app.shows("Sent"), "nothing was sent");
}
