use super::*;
use crate::ui::{
    test_support::press_without_settling,
    titlebar::menu::{MENU_W, MenuMotion, menu_panel_frame},
};
use std::{
    cell::Cell,
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};

use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

#[component]
fn MenuUnderlayProbe() -> impl IntoElement {
    let pressed = signal(false);
    view()
        .relative()
        .w_full()
        .h_full()
        .child(
            view()
                .absolute()
                .top(px(TITLE_ROW_H * 2.0))
                .right(px(MENU_W / 4.0))
                .child(prims::quiet_action("underlay", "Press", move || {
                    pressed.set(true)
                })),
        )
        .child(when(
            move || pressed.get(),
            || prims::ink("Underlay pressed"),
        ))
        .child(pane_menu_probe())
}

#[derive(Clone, PartialEq, Props)]
struct MenuMotionProbeProps {
    content: Option<Renderer<bool>>,
}

#[component]
fn MenuMotionProbe(props: MenuMotionProbeProps) -> impl IntoElement {
    provide_context(MenuMotion::new(signal(false)));
    props.content.unwrap().render("menu-motion", true)
}

fn menu_motion_contents(samples: Sender<(f32, f32)>) -> impl IntoElement {
    // The probe's component makes the motion once: the renderer makes its
    // content again when the reduce-motion setting changes, and the panel and
    // its exit timer must outlive that.
    let menu: MenuMotion = use_context().expect("the probe provides its menu motion");
    let read_task = Cell::new(None::<Spawned<()>>);

    view()
        .test_id("menu-motion-probe")
        .relative()
        .w(px(600.0))
        .h(px(400.0))
        .child(prims::quiet_action(
            "menu-motion-toggle",
            "Toggle",
            move || menu.toggle(),
        ))
        .child(when(
            move || menu.is_visible(),
            move || {
                menu_panel_frame(menu, "menu-motion-panel")
                    .child(prims::ink("Menu"))
                    .into_element()
            },
        ))
        .child(prims::quiet_action("menu-motion-read", "Read", move || {
            let samples = samples.clone();
            read_task.set(Some(spawn(async move {
                let _ = samples.send(menu.sample_values().await);
            })));
        }))
}

fn menu_values(app: &mut Headless, samples: &Receiver<(f32, f32)>) -> (f32, f32) {
    press_without_settling(app, "id:menu-motion-read");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        app.catch_up();
        match samples.recv_timeout(Duration::from_millis(10)) {
            Ok(value) => return value,
            Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
            Err(error) => panic!("read menu motion: {error}"),
        }
    }
}

fn menu_item_count(app: &Headless) -> usize {
    [
        "title-menu-open-folder",
        "title-menu-new-file",
        "title-menu-paste",
        "title-menu-open-sample",
        "title-menu-save",
        "title-menu-save-as",
        "title-menu-web",
        "title-menu-translate",
        "title-menu-review-selection",
        "title-menu-context",
        "title-menu-settings",
        "title-menu-quit",
    ]
    .iter()
    .filter(|id| app.screen().matches(&format!("id:{id}")).unwrap())
    .count()
}

#[test]
fn closing_the_welcome_menu_keeps_its_items_frozen_during_exit() {
    let mut app = manual_app(nsh_testing::windowed_root::<WelcomeMenuProbe>());
    app.wait_for("id:welcome")
        .expect("the welcome page before opening a document");
    press_without_settling(&app, "id:title-settings");
    app.wait_for("id:title-menu-new-file")
        .expect("the title menu's New file row");

    let item_count = menu_item_count(&app);
    assert_eq!(item_count, 6, "welcome menu items before New file");

    press_without_settling(&app, "id:title-menu-new-file");
    for _ in 0..2 {
        app.next_frame(Duration::from_millis(16)).unwrap();
    }

    assert!(
        app.screen().matches("id:title-file-name").unwrap(),
        "New file activates a document"
    );
    assert!(
        app.screen().matches("id:title-menu").unwrap(),
        "the menu remains mounted during its exit"
    );
    assert_eq!(
        menu_item_count(&app),
        item_count,
        "the fading menu must retain its welcome item set"
    );
}

#[test]
fn compatibility_state_stays_with_the_snapshot_when_the_menu_fades() {
    let mut app = manual_app(nsh_testing::windowed_root::<PaneMenuProbe>());
    app.wait_for("id:title-settings")
        .expect("the title settings action");
    press_without_settling(&app, "id:title-settings");
    let compatibility = "id:title-menu-web";
    app.wait_for("id:title-menu-web >> text:Off")
        .expect("compatibility is off before the press");

    press_without_settling(&app, compatibility);
    for _ in 0..2 {
        app.next_frame(Duration::from_millis(16))
            .expect("advance during the menu exit");
    }

    assert!(app.screen().matches("id:title-menu").unwrap());
    assert_eq!(
        app.screen()
            .press_target(compatibility)
            .expect("the compatibility row selector"),
        None,
        "closed menu rows cannot receive presses during the exit"
    );
    assert!(
        app.screen()
            .matches("id:title-menu-web >> text:Off")
            .unwrap()
    );
    assert!(
        !app.screen()
            .matches("id:title-menu-web >> text:On")
            .unwrap()
    );
    press_without_settling(&app, "id:title-settings");
    app.wait_for("id:title-menu-web >> text:On")
        .expect("the reopened menu reflects the new preference");
}

#[test]
fn a_fading_menu_leaves_the_underlay_pressable() {
    let mut app = manual_app(nsh_testing::windowed_root::<MenuUnderlayProbe>());
    let settings = "id:title-settings";
    let row = "id:title-menu-web";
    app.wait_for(settings).expect("the settings action");
    app.press(settings).expect("open the menu");
    let row_id = app
        .screen()
        .press_target(row)
        .unwrap()
        .expect("the open row");

    press_without_settling(&app, settings);
    for _ in 0..2 {
        app.next_frame(Duration::from_millis(16))
            .expect("advance into the menu exit");
    }
    let nodes = app.screen().layout_nodes();
    let bounds = |id| {
        nodes
            .iter()
            .find(|node| node.test_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} is mounted"))
            .bounds
    };
    assert!(bounds("title-menu").contains(&bounds("underlay").center()));
    assert!(nodes.iter().any(|node| node.id == row_id));
    assert!(!app.screen().matches("id:title-menu-scrim").unwrap());
    app.press(row)
        .expect_err("the fading row cannot take a press");
    app.press("id:underlay")
        .expect("press behind the fading menu");
    assert!(app.screen().matches("text:Underlay pressed").unwrap());
}

#[test]
fn closing_and_reopening_the_menu_retargets_its_live_opacity_and_scale() {
    let (sent, samples) = mpsc::channel();
    let mut app = manual_app(nsh_testing::windowed_root_with::<MenuMotionProbe>(
        move || {
            let sent = sent.clone();
            MenuMotionProbeProps {
                content: Some(Renderer::new(move |_| menu_motion_contents(sent.clone()))),
            }
        },
    ));
    app.wait_for("id:menu-motion-toggle")
        .expect("the menu control");

    let toggle = "id:menu-motion-toggle";
    press_without_settling(&app, toggle);
    for _ in 0..3 {
        app.next_frame(Duration::from_millis(16)).unwrap();
    }
    let entering = menu_values(&mut app, &samples);
    assert!(
        entering.0 > 0.05 && entering.0 < 0.99,
        "mid-enter opacity: {}",
        entering.0
    );
    assert!(
        entering.1 > motion::MENU_SCALE + 0.001 && entering.1 < 0.999,
        "mid-enter scale must be between its floor and 1: {}",
        entering.1
    );

    press_without_settling(&app, toggle);
    let leaving = menu_values(&mut app, &samples);
    assert!(
        (leaving.0 - entering.0).abs() <= 0.01,
        "close starts at opacity {}, got {}",
        entering.0,
        leaving.0
    );
    assert!(
        (leaving.1 - entering.1).abs() <= 0.001,
        "close starts at scale {}, got {}",
        entering.1,
        leaving.1
    );
    for _ in 0..2 {
        app.next_frame(Duration::from_millis(16)).unwrap();
    }
    let closing = menu_values(&mut app, &samples);
    assert!(
        closing.0 > 0.05 && closing.0 < leaving.0,
        "mid-exit opacity: {}",
        closing.0
    );
    assert!(
        (closing.1 - entering.1).abs() <= 0.001,
        "mid-exit scale must preserve its in-flight value: {} to {}",
        entering.1,
        closing.1
    );

    press_without_settling(&app, toggle);
    let reopening = menu_values(&mut app, &samples);
    assert!(
        (reopening.0 - closing.0).abs() <= 0.01,
        "reopening at the same clock time must preserve opacity: {} to {}",
        closing.0,
        reopening.0
    );
    assert!(
        (reopening.1 - closing.1).abs() <= 0.001,
        "reopening at the same clock time must preserve scale: {} to {}",
        closing.1,
        reopening.1
    );

    for _ in 0..2 {
        app.next_frame(Duration::from_millis(16)).unwrap();
    }
    let advancing = menu_values(&mut app, &samples);
    assert!(
        advancing.0 > reopening.0,
        "reopened opacity advances toward 1: {} to {}",
        reopening.0,
        advancing.0
    );
    assert!(
        advancing.1 > reopening.1,
        "reopened scale advances toward 1: {} to {}",
        reopening.1,
        advancing.1
    );
}

#[test]
fn disabling_reduced_motion_during_menu_exit_still_unmounts_the_panel() {
    let (sent, _samples) = mpsc::channel();
    let mut app = manual_app(nsh_testing::windowed_root_with::<MenuMotionProbe>(
        move || {
            let sent = sent.clone();
            MenuMotionProbeProps {
                content: Some(Renderer::new(move |_| menu_motion_contents(sent.clone()))),
            }
        },
    ));
    app.wait_for("id:menu-motion-toggle")
        .expect("the menu control");
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("enable reduced motion");

    press_without_settling(&app, "id:menu-motion-toggle");
    app.wait_for("id:menu-motion-panel")
        .expect("the menu panel opens");
    app.wait(Duration::from_millis(motion::REDUCED_CROSSFADE_MS as u64))
        .expect("finish the menu entrance");

    press_without_settling(&app, "id:menu-motion-toggle");
    app.wait(Duration::from_millis(
        motion::REDUCED_CROSSFADE_MS as u64 / 2,
    ))
    .expect("advance partway through the reduced-motion exit");
    let mounted_mid_exit = app.screen().matches("id:menu-motion-panel").unwrap();

    app.set_environment("motion enabled", |env| env.reduce_motion = false)
        .expect("disable reduced motion");
    app.wait(Duration::from_millis(
        motion::REDUCED_CROSSFADE_MS as u64 / 2 + 20,
    ))
    .expect("advance past the original menu exit deadline");

    assert!(
        mounted_mid_exit && !app.screen().matches("id:menu-motion-panel").unwrap(),
        "the menu panel must stay mounted during its exit and unmount after it"
    );
}

#[component]
fn MenuEscapeFocusProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active_tab().expect("the tab");
    let target = element_ref();
    state.attach_document_view(tab.id, target);
    let menu_state = state.clone();
    let other = element_ref();
    let target_focused = signal(false);
    let other_focused = signal(false);
    let menu_target = target_focused;
    view()
        .flex_col()
        .w(px(600.0))
        .h(px(500.0))
        .child(
            view()
                .test_id("menu-focus-target")
                .element_ref(&target)
                .focusable(true)
                .on_focus(move || target_focused.set(true))
                .child(prims::ink("document")),
        )
        .child(
            view()
                .test_id("menu-focus-other")
                .element_ref(&other)
                .focusable(true)
                .on_focus(move || other_focused.set(true))
                .child(prims::ink("other")),
        )
        .child(
            view()
                .test_id("menu-open")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    menu_target.set(false);
                    other.focus();
                    menu_state.title_menu_open.set(true);
                })
                .child(prims::ink("open the menu")),
        )
        .child(
            text(move || {
                format!(
                    "target: {} other: {}",
                    target_focused.get(),
                    other_focused.get()
                )
            })
            .test_id("menu-focus-state"),
        )
        .child(title_row(state, Language::English))
}

#[test]
fn escape_closes_the_menu_and_returns_focus_to_the_document() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<MenuEscapeFocusProbe>());
    config.environment.os = nsh_core::platform::Os::Linux;
    let mut app = Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(600.0), Points(500.0)))
        .expect("viewport");
    app.wait_for("id:menu-open").expect("the probe renders");
    app.press("id:menu-open").expect("open the menu");
    app.wait_for("id:title-menu-open-folder")
        .expect("the menu is open");
    app.wait_for("text:target: false other: true")
        .expect("the other control holds the focus");
    app.press_key("escape").expect("close the menu");
    app.wait_for_gone("id:title-menu-open-folder", Duration::from_secs(2))
        .expect("the menu closed");
    app.wait_for("text:target: true other: true")
        .expect("the document view took the focus back");
}
