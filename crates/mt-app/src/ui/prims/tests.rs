use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless};

use super::*;

#[test]
fn a_hovered_actions_label_steps_to_its_hover_ink() {
    use nsh_core::{
        platform::ColorScheme,
        tailwind::state::{FOCUSED, HOVERED},
    };

    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the harness");
    app.wait_for("id:harness-danger").expect("the harness");
    for (id, text, hovered, resting) in [
        (
            "harness-quiet",
            "Quiet",
            tokens::LIGHT.ink,
            tokens::LIGHT.ink_rest,
        ),
        (
            "harness-primary",
            "Primary",
            tokens::LIGHT.ink,
            tokens::LIGHT.ink,
        ),
        (
            "harness-danger",
            "Danger",
            tokens::LIGHT.danger,
            tokens::LIGHT.ink_rest,
        ),
    ] {
        let node = node_with(&app, id);
        app.engine().control().set_states(node, HOVERED);
        app.settle();
        let style = app
            .screen()
            .span_style(&format!("id:{id} >> text:/^{text}$/"))
            .expect("the hovered label");
        assert_eq!(style.color, hovered, "{id} hovers in its ink");
        assert!(style.decoration.underline, "{id} hovers underlined");
        app.engine().control().set_states(node, 0);
        app.settle();
        let style = app
            .screen()
            .span_style(&format!("id:{id} >> text:/^{text}$/"))
            .expect("the resting label");
        assert_eq!(style.color, resting, "{id} rests again");

        app.press_key("a").expect("keyboard modality");
        app.engine().control().set_states(node, FOCUSED);
        app.settle();
        let style = app
            .screen()
            .span_style(&format!("id:{id} >> text:/^{text}$/"))
            .expect("the focused label");
        assert_eq!(style.color, hovered, "{id} focuses in its ink");
        app.engine().control().set_states(node, 0);
        app.settle();
    }
}

#[test]
fn script_runs_follow_primary_scripts_and_keep_graphemes_whole() {
    for (input, expected) in [
        ("A·B", vec![(false, "A·B")]),
        ("e\u{0305}", vec![(false, "e\u{0305}")]),
        ("中\u{05B0}", vec![(true, "中\u{05B0}")]),
        ("中文·中文", vec![(true, "中文·中文")]),
        ("中文, Latin", vec![(true, "中文, "), (false, "Latin")]),
        ("Latin, 中文", vec![(false, "Latin, "), (true, "中文")]),
        ("·中文", vec![(true, "·中文")]),
    ] {
        let runs = script_runs(input);
        assert_eq!(
            runs.iter()
                .map(|run| (run.is_cjk, run.text.as_str()))
                .collect::<Vec<_>>(),
            expected,
            "{input}"
        );
    }
}

/// One action of each option: a chosen one, a disabled one, one with its
/// own accessible name, and one in the card frame.
#[component]
fn OptionsHarness() -> impl IntoElement {
    let chosen = signal(true);
    let disabled = signal(true);
    let ring = signal(true);
    view()
        .flex_col()
        .child(action(
            "options-chosen",
            "Chosen",
            ActionTone::Quiet,
            ActionOptions {
                chosen: Some(chosen.into_reactive()),
                ..Default::default()
            },
            move || chosen.set(!chosen.get_untracked()),
        ))
        .child(action(
            "options-disabled",
            "Disabled",
            ActionTone::Quiet,
            ActionOptions {
                disabled: Some(disabled.into_reactive()),
                ..Default::default()
            },
            move || disabled.set(false),
        ))
        .child(action(
            "options-named",
            "Named",
            ActionTone::Quiet,
            ActionOptions {
                name: Some(SharedString::from("Named action name").into_reactive()),
                ..Default::default()
            },
            || {},
        ))
        .child(action(
            "options-framed",
            "Framed",
            ActionTone::Full,
            ActionOptions {
                framed: true,
                ring: Some(ring.into_reactive()),
                ..Default::default()
            },
            move || ring.set(!ring.get_untracked()),
        ))
}

#[test]
fn a_chosen_action_announces_and_draws_as_selected() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        OptionsHarness,
    >()))
    .expect("start the options harness");
    app.wait_for("id:options-chosen")
        .expect("the chosen action");
    let chosen = app
        .screen()
        .span_style("id:options-chosen >> text:/^Chosen$/")
        .expect("the chosen label")
        .color;
    assert!(
        [tokens::DARK.ink, tokens::LIGHT.ink].contains(&chosen),
        "a chosen action draws in full ink: {chosen:?}"
    );
    assert!(
        app.screen()
            .accessibility_state("id:options-chosen")
            .expect("the chosen state")
            .selected,
        "a chosen action announces its selected state"
    );
    app.press("id:options-chosen").expect("choose again");
    let resting = app
        .screen()
        .span_style("id:options-chosen >> text:/^Chosen$/")
        .expect("the resting label")
        .color;
    assert!(
        [tokens::DARK.ink_rest, tokens::LIGHT.ink_rest].contains(&resting),
        "an unchosen action rests: {resting:?}"
    );
    assert!(
        !app.screen()
            .accessibility_state("id:options-chosen")
            .expect("the unchosen state")
            .selected,
        "an unchosen action stops announcing selected"
    );
}

#[test]
fn a_disabled_action_refuses_the_press() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        OptionsHarness,
    >()))
    .expect("start the options harness");
    app.wait_for("id:options-disabled")
        .expect("the disabled action");
    assert!(
        !app.screen()
            .enabled("id:options-disabled")
            .expect("the disabled state"),
        "the option starts disabled"
    );
    assert!(
        app.press("id:options-disabled").is_err(),
        "a disabled action takes no press"
    );
    assert!(
        !app.screen()
            .enabled("id:options-disabled")
            .expect("the disabled state"),
        "the refused press left it disabled"
    );
}

#[test]
fn an_action_carries_its_own_accessible_name() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        OptionsHarness,
    >()))
    .expect("start the options harness");
    app.wait_for("id:options-named").expect("the named action");
    let node = node_with(&app, "options-named");
    assert_eq!(
        app.screen()
            .press_target("role:button[Named action name]")
            .expect("selector"),
        Some(node),
        "the accessible name differs from the visible label"
    );
}

/// One of each action, and a line that counts the presses they hear.
#[component]
fn Harness() -> impl IntoElement {
    let presses = signal(0u32);
    view()
        .flex_col()
        .child(quiet_action("harness-quiet", "Quiet", move || {
            presses.update(|n| *n += 1)
        }))
        .child(primary_action("harness-primary", "Primary", move || {
            presses.update(|n| *n += 1)
        }))
        .child(danger_action("harness-danger", "Danger", move || {
            presses.update(|n| *n += 1)
        }))
        .child(
            press_feedback(view())
                .test_id("harness-row")
                .on_press(move || presses.update(|n| *n += 1))
                .child(rest("A row")),
        )
        .child(view().test_id("harness-presses").child(ink(move || {
            SharedString::from(format!("{} presses", presses.get()))
        })))
        .child(faint("A caption"))
}

/// A caption is text someone must read: it draws in caption ink, which
/// reads at 4.5:1 on the room, not in the non-text faint ink.
#[test]
fn a_caption_reads_at_4_5_to_1() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
        .expect("start the harness");
    app.wait_for("text:A caption").expect("the caption");
    let color = app
        .screen()
        .span_style("text:A caption")
        .expect("the caption's style")
        .color;
    let palette = [&tokens::DARK, &tokens::LIGHT]
        .into_iter()
        .find(|p| p.ink_caption == color)
        .unwrap_or_else(|| panic!("the caption is {color:?}, not caption ink"));
    let room = nsh_core::Hsla::from(palette.room);
    let ratio = room.blend(nsh_core::Hsla::from(color)).contrast_ratio(room);
    assert!(ratio >= 4.5, "the caption is {ratio:.2}:1 on the room");
}

/// Every UI text primitive keeps 0.6.1's 18pt line: the box a caller pins
/// is layout, not the type's own line height.
#[test]
fn every_text_primitive_declares_the_ui_line_height() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
        .expect("start the harness");
    app.wait_for("id:harness-presses").expect("the harness");
    for selector in ["text:A row", "text:0 presses", "text:A caption"] {
        assert_eq!(
            app.screen()
                .span_style(selector)
                .expect(selector)
                .line_height,
            px(TYPE_UI_LINE),
            "{selector}"
        );
    }
}

/// The node carrying `test_id` on the headless screen.
fn node_with(app: &Headless, test_id: &str) -> nsh_core::NodeId {
    let nodes: Vec<_> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| node.test_id.as_deref() == Some(test_id))
        .collect();
    assert_eq!(nodes.len(), 1, "one view carries `{test_id}`");
    nodes[0].id
}

/// An action's test id names the pressable button itself — the element UI
/// Automation exposes, so its AutomationId — not a plain view around it
/// that no accessibility tree shows.
#[test]
fn an_actions_test_id_is_on_the_button_itself() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
        .expect("start the harness");
    app.wait_for("id:harness-presses").expect("the harness");
    for (id, name) in [("harness-quiet", "Quiet"), ("harness-primary", "Primary")] {
        let node = node_with(&app, id);
        assert_eq!(
            app.screen()
                .press_target(&format!("id:{id}"))
                .expect("selector"),
            Some(node),
            "`{id}` is the control a press goes to"
        );
        assert_eq!(
            app.screen()
                .press_target(&format!("role:button[{name}]"))
                .expect("selector"),
            Some(node),
            "`{id}` is the button named {name}"
        );
    }
    app.press("id:harness-quiet")
        .expect("press the quiet action");
    app.press("id:harness-primary")
        .expect("press the primary action");
    app.wait_for("text:2 presses").expect("both presses heard");
}

#[test]
fn all_three_controls_show_the_pressed_plate_before_activation() {
    use nsh_core::geometry::point;

    for id in ["harness-quiet", "harness-primary", "harness-row"] {
        let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
            .expect("start");
        let selector = format!("id:{id}");
        app.wait_for(&selector).expect("control");
        assert_eq!(
            app.screen()
                .view_style(&selector)
                .unwrap()
                .unwrap()
                .background_color,
            None
        );
        app.drag_and_hold(&selector, point(px(0.0), px(0.0)), DragOptions::default())
            .expect("pointer down");
        // Headless sends the gesture, but the platform normally reports
        // the native active state separately.
        let node = node_with(&app, id);
        let engine = app.engine().control();
        engine.set_states(node, nsh_core::tailwind::state::PRESSED);
        app.settle();
        let color = app
            .screen()
            .view_style(&selector)
            .unwrap()
            .unwrap()
            .background_color;
        assert!(
            [&tokens::DARK, &tokens::LIGHT]
                .iter()
                .any(|palette| color == Some(palette.ink_at(0.16).0)),
            "{id} did not show the pressed plate: {color:?}"
        );
        app.wait_for("text:0 presses")
            .expect("press does not fire on down");
        engine.set_states(node, 0);
        app.drop_held().expect("pointer up");
        app.wait_for("text:1 presses")
            .expect("activated on release");
    }
}

#[test]
fn a_theme_switch_does_not_transition_a_stationary_hover_plate() {
    use std::sync::{Arc, Mutex};

    use nsh_core::{MountItem, platform::ColorScheme};

    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.reduce_motion = false;
    let mut app = Headless::start(config).expect("start the harness");
    app.wait_for("id:harness-quiet").expect("the quiet action");
    let control = node_with(&app, "harness-quiet");
    app.engine()
        .control()
        .set_states(control, nsh_core::tailwind::state::HOVERED);
    app.settle();
    assert_eq!(
        app.screen()
            .view_style("id:harness-quiet")
            .unwrap()
            .unwrap()
            .background_color,
        Some(tokens::LIGHT.ink_at(0.06).0),
        "the light hover plate is visible before the theme changes"
    );

    let updates = Arc::new(Mutex::new(Vec::new()));
    app.observe({
        let updates = updates.clone();
        move |_, batch| {
            for item in &batch.items {
                if let MountItem::ViewStyle { id, style } = item
                    && *id == control
                {
                    updates
                        .lock()
                        .expect("lock the test record")
                        .push((style.background_color, style.transition));
                }
            }
        }
    });
    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("report OS appearance");

    let first_dark_update = updates
        .lock()
        .expect("lock the test record")
        .iter()
        .find(|(background, _)| *background == tokens::DARK.ink_at(0.06))
        .copied()
        .unwrap_or_else(|| panic!("the hovered control never took the dark plate"));
    assert!(
        first_dark_update
            .1
            .is_none_or(|transition| transition.duration == 0.0),
        "the theme's hover plate applies without a transition: {first_dark_update:?}"
    );
}

#[test]
fn a_theme_switch_uses_one_duration_for_the_label_and_its_plate() {
    use std::sync::{Arc, Mutex};

    use nsh_core::{MountItem, platform::ColorScheme};

    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<Harness>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.reduce_motion = false;
    let mut app = Headless::start(config).expect("start the harness");
    app.wait_for("id:harness-quiet").expect("the quiet action");
    let control = node_with(&app, "harness-quiet");
    app.engine()
        .control()
        .set_states(control, nsh_core::tailwind::state::HOVERED);
    app.settle();
    let label = app
        .screen()
        .id("id:harness-quiet >> text:/^Quiet$/")
        .expect("the action's label");

    let updates = Arc::new(Mutex::new(Vec::<MountItem>::new()));
    app.observe({
        let updates = updates.clone();
        move |_, batch| {
            updates
                .lock()
                .expect("lock the test record")
                .extend(batch.items.iter().cloned());
        }
    });
    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("report OS appearance");

    let updates = updates.lock().expect("lock the test record");
    let plate = updates
        .iter()
        .find_map(|item| match item {
            MountItem::ViewStyle { id, style }
                if *id == control && style.background_color == tokens::DARK.ink_at(0.06) =>
            {
                Some(style.transition)
            }
            _ => None,
        })
        .expect("the hovered control took the dark plate");
    let label_transition = updates
        .iter()
        .find_map(|item| match item {
            MountItem::ViewStyle { id, style } if *id == label => Some(style.transition),
            _ => None,
        })
        .expect("the label took the theme's transition with its plate");
    assert!(
        plate.is_none_or(|transition| transition.duration == 0.0),
        "the plate snaps to the theme: {plate:?}"
    );
    assert!(
        label_transition.is_none_or(|transition| transition.duration == 0.0),
        "the label snaps with its plate: {label_transition:?}"
    );
}

#[test]
fn press_down_does_not_transition_the_pressed_plate() {
    use std::sync::{Arc, Mutex};

    use nsh_core::MountItem;

    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<Harness>()))
        .expect("start the harness");
    app.wait_for("id:harness-presses").expect("the harness");
    app.drag_and_hold(
        "id:harness-quiet",
        nsh_core::geometry::point(px(0.0), px(0.0)),
        DragOptions::default(),
    )
    .expect("pointer down");
    let node = node_with(&app, "harness-quiet");
    let engine = app.engine().control();
    let transitions = Arc::new(Mutex::new(Vec::new()));
    app.observe({
        let transitions = transitions.clone();
        move |_, batch| {
            for item in &batch.items {
                if let MountItem::ViewStyle { id, style } = item
                    && *id == node
                {
                    transitions
                        .lock()
                        .expect("lock the test record")
                        .push(style.transition);
                }
            }
        }
    });
    engine.set_states(node, nsh_core::tailwind::state::PRESSED);
    app.settle();
    let transition = transitions
        .lock()
        .expect("lock the test record")
        .last()
        .copied()
        .unwrap_or_else(|| panic!("press-down emitted no style update"));
    assert_eq!(transition, None, "the pressed plate snaps on");
    app.wait_for("text:0 presses")
        .expect("press does not fire on down");
    engine.set_states(node, 0);
    app.drop_held().expect("pointer up");
    app.wait_for("text:1 presses")
        .expect("activated on release");
}
