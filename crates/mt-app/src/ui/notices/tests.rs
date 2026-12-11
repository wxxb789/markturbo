use std::{
    cell::Cell,
    sync::mpsc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use nsh_engine::{EngineConfig, Environment, Points};
use nsh_testing::Headless;

use super::guard::names_line;
use super::*;
use crate::ui::{
    motion,
    test_support::{press_and_catch_up, probe_file},
};

#[derive(Clone, PartialEq, Props)]
struct StatusProbeProps {
    content: Option<Renderer<bool>>,
}

#[component]
fn StatusProbe(props: StatusProbeProps) -> impl IntoElement {
    let state = AppState::new();
    let presence = StatusPresence::new(state.clone());
    provide_context(Probe { state, presence });
    props.content.unwrap().render("status-probe", true)
}

/// The probe's status state and presence, made once by the probe's component.
///
/// A renderer makes its content again when what the closure read changes, and
/// the status line reads the reduce-motion setting: made in the content, the
/// presence (and the hold it started) would restart with the setting. nsh
/// 0.9.0 `element/renderer.rs` keeps content by key and value.
#[derive(Clone)]
struct Probe {
    state: AppState,
    presence: StatusPresence,
}

#[component]
fn StatusClearProbe() -> impl IntoElement {
    let state = AppState::new();
    let clear_state = state.clone();
    view()
        .test_id("status-clear-trigger")
        .on_press(move |_: &PressEvent| {
            clear_state.notify("First status");
            let first = clear_state.status_generation.latest();
            clear_state.notify_held("Second status");
            clear_status_if_current(&clear_state, first);

            let second = clear_state.status_generation.latest();
            clear_state.notify_held("Second status");
            clear_status_if_current(&clear_state, second);
        })
        .child(prims::ink("Trigger status clear"))
        .child(text(move || state.status.get().text))
}

fn status_probe_content(samples: mpsc::Sender<f32>) -> impl IntoElement {
    let Probe { state, presence } = use_context().expect("the probe provides its status state");
    let start = state.clone();
    let takeover = state.clone();
    let opacity = presence.opacity;
    let read_task = Cell::new(None::<Spawned<()>>);
    view()
        .w(px(400.0))
        .h(px(120.0))
        .flex_col()
        .child(
            view()
                .test_id("status-start")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    start.notify("First status");
                })
                .child(prims::ink("Start status")),
        )
        .child(
            view()
                .test_id("status-takeover")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    takeover.notify_held("Second status");
                })
                .child(prims::ink("Take over")),
        )
        .child(
            view()
                .test_id("status-opacity-read")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    let samples = samples.clone();
                    read_task.set(Some(spawn(async move {
                        let _ = samples.send(opacity.value().await);
                    })));
                })
                .child(prims::ink("Read opacity")),
        )
        .child(status_line(state, Language::English, presence))
}

fn set_reduced_motion_without_settling(app: &mut Headless, reduced: bool) {
    let environment = Environment {
        window: nsh_core::Size::new(Points(400.0), Points(120.0)),
        reduce_motion: reduced,
        ..Default::default()
    };
    let (sent, received) = mpsc::channel();
    {
        let engine = app.engine().control();
        engine.set_environment(environment);
        engine.flush(move |_| {
            let _ = sent.send(());
        });
    }
    received.recv_timeout(Duration::from_secs(5)).unwrap();
    app.catch_up();
}

fn status_app(samples: mpsc::Sender<f32>) -> Headless {
    let root = nsh_testing::windowed_root_with::<StatusProbe>(move || {
        let samples = samples.clone();
        StatusProbeProps {
            content: Some(Renderer::new(move |_| {
                status_probe_content(samples.clone())
            })),
        }
    });
    let mut config = EngineConfig::new(root);
    config.clock = nsh_core::time::Clock::manual(SystemTime::now());
    let mut app = Headless::start(config).expect("start the status harness");
    app.set_viewport(nsh_core::Size::new(Points(400.0), Points(120.0)))
        .expect("set the viewport");
    app.wait_for("id:status-start")
        .expect("the status harness mounts");
    app
}

fn status_opacity(app: &mut Headless, samples: &mpsc::Receiver<f32>) -> f32 {
    press_and_catch_up(app, "id:status-opacity-read");
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        app.catch_up();
        match samples.recv_timeout(Duration::from_millis(10)) {
            Ok(values) => return values,
            Err(mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() < deadline => {}
            Err(error) => panic!("read status opacity: {error}"),
        }
    }
}

#[test]
fn a_new_status_takes_over_during_the_previous_exit() {
    let (sent, samples) = mpsc::channel();
    let mut app = status_app(sent);
    press_and_catch_up(&mut app, "id:status-start");
    assert!(app.screen().shows("First status"));
    app.next_frame(Duration::from_millis(16))
        .expect("start the status timers");

    let before_old_clear =
        motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 + motion::EXIT_MS as u64 / 2;
    app.wait(Duration::from_millis(before_old_clear))
        .expect("advance halfway through the old status exit");
    assert!(app.screen().shows("First status"));
    let old_opacity = status_opacity(&mut app, &samples);
    assert!(
        old_opacity > 0.0 && old_opacity < 1.0,
        "the old status must be partway through its exit, got {old_opacity}"
    );

    press_and_catch_up(&mut app, "id:status-takeover");
    assert!(app.screen().shows("Second status"));

    app.wait(Duration::from_millis(motion::ENTER_MS as u64 + 16))
        .expect("finish the replacement's enter animation");
    let opacity = status_opacity(&mut app, &samples);
    assert!(
        (opacity - 1.0).abs() < 0.001,
        "the replacement status opacity must reach 1, got {opacity}"
    );

    app.wait(Duration::from_millis(motion::EXIT_MS as u64 + 250))
        .expect("advance past the old status clear deadline");
    assert!(
        app.screen().shows("Second status"),
        "the old status timeout must not clear its replacement"
    );
}

#[test]
fn a_held_status_stays_opaque_after_the_previous_hold_expires() {
    let (sent, samples) = mpsc::channel();
    let mut app = status_app(sent);
    press_and_catch_up(&mut app, "id:status-start");
    app.wait(Duration::from_millis(motion::ENTER_MS as u64 + 16))
        .expect("advance into the first status hold");
    press_and_catch_up(&mut app, "id:status-takeover");

    app.wait(Duration::from_millis(motion::STATUS_HOLD_MS))
        .expect("cross the old hold deadline");
    app.wait(Duration::from_millis(motion::EXIT_MS as u64 + 16))
        .expect("advance past the old fade");
    let opacity = status_opacity(&mut app, &samples);
    assert!(
        app.screen().shows("Second status") && (opacity - 1.0).abs() < 0.001,
        "the held replacement must stay fully visible, got opacity {opacity}"
    );
}

#[test]
fn reduced_motion_does_not_restart_a_fading_status() {
    let (sent, samples) = mpsc::channel();
    let mut app = status_app(sent);
    press_and_catch_up(&mut app, "id:status-start");
    assert!(app.screen().shows("First status"));
    app.next_frame(Duration::from_millis(16))
        .expect("start the status timers");

    let until_mid_exit =
        motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 + motion::EXIT_MS as u64 / 2 - 16;
    app.wait(Duration::from_millis(until_mid_exit))
        .expect("advance halfway through the status exit");
    let before = status_opacity(&mut app, &samples);
    assert!(
        before > 0.0 && before < 1.0,
        "the status must be partway through its exit, got {before}"
    );

    app.set_environment("setReducedMotion(true)", |environment| {
        environment.reduce_motion = true;
    })
    .expect("enable reduced motion");
    app.wait(Duration::from_millis(16))
        .expect("advance the existing status exit");
    let after = status_opacity(&mut app, &samples);
    let opacity_did_not_rise = after <= before;

    app.wait(Duration::from_millis(motion::EXIT_MS as u64 / 2))
        .expect("advance to the original status clear deadline");
    let cleared_on_time = !app.screen().shows("First status");
    assert!(
        opacity_did_not_rise && cleared_on_time,
        "changing motion settings must not restart a fading status: opacity {before} -> {after} (non-rising: {opacity_did_not_rise}); cleared by the original deadline: {cleared_on_time}"
    );
}

#[test]
fn reduced_motion_mid_exit_caps_a_long_remaining_fade() {
    let (sent, samples) = mpsc::channel();
    let mut app = status_app(sent);
    press_and_catch_up(&mut app, "id:status-start");
    app.next_frame(Duration::from_millis(16))
        .expect("start the status timers");
    app.wait(Duration::from_millis(
        motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 - 16,
    ))
    .expect("advance to the status exit timer");
    app.wait(Duration::from_millis(16))
        .expect("cross the status exit timer");
    app.wait(Duration::from_millis(16))
        .expect("advance into the status exit");
    let before = status_opacity(&mut app, &samples);
    assert!(
        before > 0.0 && before < 1.0,
        "the status exit must be in progress, got {before}"
    );

    set_reduced_motion_without_settling(&mut app, true);
    app.wait(Duration::from_millis(110))
        .expect("finish the reduced-motion exit");
    let after = status_opacity(&mut app, &samples);
    let hidden_within_cap = !app.screen().shows("First status");
    assert!(
        after.abs() < 0.001 && hidden_within_cap,
        "reduced motion must finish the in-progress exit within 100ms: opacity {after}; cleared: {hidden_within_cap}"
    );
}

#[test]
fn reduced_motion_mid_entry_snaps_the_rise_without_replaying_or_restarting_the_hold() {
    use nsh_core::{
        MountItem,
        animation::{AnimationOp, Driver},
    };

    let (sent, _) = mpsc::channel();
    let mut app = status_app(sent);
    let (sent, batches) = mpsc::channel();
    app.observe(move |_, batch| {
        let _ = sent.send(batch.items.clone());
    });
    press_and_catch_up(&mut app, "id:status-start");
    app.wait(Duration::from_millis(64))
        .expect("advance partway through the status entry");
    let entry: Vec<_> = batches.try_iter().flatten().collect();
    let entry_node = |target| {
        entry.iter().find_map(|item| match item {
            MountItem::Animation(AnimationOp::Start {
                node,
                driver: Driver::Timing {
                    to, duration_ms, ..
                },
                ..
            }) if *to == target && *duration_ms == motion::ENTER_MS => Some(*node),
            _ => None,
        })
    };
    let opacity = entry_node(1.0).expect("the notice starts fading in");
    let rise = entry_node(0.0).expect("the notice starts rising");

    set_reduced_motion_without_settling(&mut app, true);
    let interrupted: Vec<_> = batches.try_iter().flatten().collect();
    let snapped = interrupted.iter().any(|item| {
        matches!(
            item,
            MountItem::Animation(AnimationOp::Set { node, value: 0.0 }) if *node == rise
        )
    });
    let opacity_ops: Vec<_> = interrupted
        .iter()
        .filter_map(|item| match item {
            MountItem::Animation(
                op @ (AnimationOp::Start { node, .. }
                | AnimationOp::Set { node, .. }
                | AnimationOp::Stop { node }),
            ) if *node == opacity => Some(op),
            _ => None,
        })
        .collect();
    assert!(
        snapped
            && matches!(
                opacity_ops.as_slice(),
                [AnimationOp::Start {
                    driver: Driver::Timing { to: 1.0, duration_ms, .. },
                    ..
                }] if *duration_ms > 0.0 && *duration_ms <= motion::REDUCED_CROSSFADE_MS
            ),
        "reduced motion must snap the rise and retarget the live opacity within 100ms: {opacity_ops:?}"
    );

    let exit_started = || {
        batches.try_iter().flatten().any(|item| {
            matches!(
                item,
                MountItem::Animation(AnimationOp::Start {
                    node,
                    driver: Driver::Timing { to: 0.0, .. },
                    ..
                }) if node == opacity
            )
        })
    };
    app.wait(Duration::from_millis(
        motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 - 65,
    ))
    .expect("advance to just before the original status exit");
    assert!(
        !exit_started(),
        "reduced motion must not start exit before the original deadline"
    );
    app.wait(Duration::from_millis(49))
        .expect("cross the original status exit deadline");
    app.catch_up();
    assert!(
        exit_started(),
        "the reduced-motion change must not postpone the original exit"
    );
    app.wait(Duration::from_millis(
        motion::REDUCED_CROSSFADE_MS as u64 + 16,
    ))
    .expect("finish the reduced-motion status exit");
    assert!(!app.screen().shows("First status"));
}

#[test]
fn reduced_motion_during_the_hold_shortens_status_exit_to_an_opacity_crossfade() {
    use nsh_core::{
        MountItem,
        animation::{AnimationOp, Driver},
    };

    let (sent, _) = mpsc::channel();
    let mut app = status_app(sent);
    let (batches_sent, batches) = mpsc::channel();
    app.observe(move |_, batch| {
        let _ = batches_sent.send(batch.items.clone());
    });

    press_and_catch_up(&mut app, "id:status-start");
    app.next_frame(Duration::from_millis(16))
        .expect("start the status timers");
    let opacity_node = batches
        .try_iter()
        .flatten()
        .find_map(|item| match item {
            MountItem::Animation(AnimationOp::Start {
                node,
                driver: Driver::Timing { to: 1.0, .. },
                ..
            }) => Some(node),
            _ => None,
        })
        .expect("the status entry opacity animation");
    app.wait(Duration::from_millis(motion::ENTER_MS as u64 - 16))
        .expect("finish the normal-motion entry before the hold");
    app.set_environment("setReducedMotion(true)", |environment| {
        environment.reduce_motion = true;
    })
    .expect("enable reduced motion during the hold");
    app.catch_up();
    let _ = batches.try_iter().count();

    app.wait(Duration::from_millis(motion::STATUS_HOLD_MS + 16))
        .expect("advance to the status exit");
    app.catch_up();
    let exit_animations: Vec<_> = batches
        .try_iter()
        .flatten()
        .filter_map(|item| match item {
            MountItem::Animation(AnimationOp::Start { node, driver, .. }) => {
                let duration = match driver {
                    Driver::Timing { duration_ms, .. } => duration_ms,
                    Driver::Spring { .. } | Driver::Decay { .. } => f32::INFINITY,
                };
                Some((node, duration))
            }
            _ => None,
        })
        .collect();
    assert!(
        exit_animations.len() == 1
            && exit_animations[0].0 == opacity_node
            && exit_animations[0].1 <= motion::REDUCED_CROSSFADE_MS,
        "the reduced-motion exit must animate only opacity for at most 100ms: {exit_animations:?}"
    );
}

#[test]
fn an_old_status_clear_does_not_remove_a_newer_notice() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        StatusClearProbe,
    >()))
    .expect("start the status-clear probe");
    app.wait_for("id:status-clear-trigger")
        .expect("the status-clear control");
    press_and_catch_up(&mut app, "id:status-clear-trigger");
    assert!(
        app.screen().shows("Second status"),
        "an old clear must not remove a newer notice, even when its text repeats"
    );
}

#[test]
fn the_clock_is_hh_mm() {
    assert_eq!(clock_hhmm(0), "00:00");
    assert_eq!(clock_hhmm(14 * 3600 + 2 * 60), "14:02");
    assert_eq!(clock_hhmm(-60), "23:59");
    assert_eq!(clock_hhmm(48 * 3600 + 30 * 60), "00:30");
}

#[test]
fn a_checkpoint_time_applies_the_platform_offset_once() {
    let at = UNIX_EPOCH + Duration::from_secs(14 * 3600 + 2 * 60);
    assert_eq!(
        checkpoint_time(at),
        clock_hhmm(14 * 3600 + 2 * 60 + local_offset_seconds())
    );
}

#[test]
fn the_guard_names_one_two_or_more_documents() {
    let one = vec!["notes.md".to_owned()];
    let two = vec!["notes.md".to_owned(), "draft.md".to_owned()];
    let four = vec![
        "notes.md".to_owned(),
        "draft.md".to_owned(),
        "spec.md".to_owned(),
        "plan.md".to_owned(),
    ];
    assert_eq!(names_line(&[], Language::English), "");
    assert_eq!(names_line(&one, Language::English), "notes.md");
    assert_eq!(names_line(&two, Language::English), "notes.md, draft.md");
    assert_eq!(
        names_line(&four, Language::English),
        "notes.md, draft.md and 2 more"
    );
    assert_eq!(
        names_line(&four, Language::Chinese),
        "notes.md、draft.md 等 4 个文件"
    );
}

#[component]
fn StatusSurfacesProbe() -> impl IntoElement {
    let state = AppState::new();
    let presence = StatusPresence::new(state.clone());
    let notify_state = state.clone();
    let editor_state = state.clone();
    let review_state = state;
    view()
        .flex_col()
        .child(prims::primary_action("probe-notify", "Notify", move || {
            notify_state.notify_undo(
                crate::state::StatusSurface::Editor,
                |_| "Cleared the counts",
                crate::state::UndoNotice {
                    label: |_| "Undo clear counts",
                    reverse: std::rc::Rc::new(|| Ok(())),
                    commit: std::rc::Rc::new(|| {}),
                },
            );
        }))
        .child(view().test_id("probe-editor").child(status_line_at(
            editor_state,
            Language::English,
            presence,
            crate::state::StatusSurface::Editor,
        )))
        .child(view().test_id("probe-review").child(status_line_at(
            review_state,
            Language::English,
            presence,
            crate::state::StatusSurface::Review,
        )))
}

#[test]
fn an_undo_renders_on_only_the_routed_surface() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        StatusSurfacesProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:probe-notify").expect("the probe");
    app.press("id:probe-notify").expect("offer the Undo");
    app.wait_for("id:probe-editor >> id:status-undo")
        .expect("the routed line carries the Undo");
    assert_eq!(
        app.screen()
            .count("id:status-undo")
            .expect("valid status-undo selector"),
        1,
        "the Undo appeared on both status lines"
    );
    assert!(
        !app.screen()
            .matches("id:probe-review >> id:status-undo")
            .expect("valid selector"),
        "the un-routed line carried the Undo"
    );
}

#[component]
fn ConflictBannerProbe() -> impl IntoElement {
    let state = AppState::new();
    let open_state = state.clone();
    let missing_state = state.clone();
    let conflict_state = state.clone();
    let banner_state = state.clone();
    let tabs = state.tabs;
    view()
        .w(px(1_200.0))
        .h(px(800.0))
        .flex_col()
        .child(prims::primary_action(
            "probe-open-plan",
            "Open",
            move || {
                open_state.open_file(probe_file("conflict-banner", "plan.md", || {
                    "# Plan\n".to_owned()
                }));
            },
        ))
        .child(
            view()
                .test_id("probe-mark-missing")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    if let Some(tab) = missing_state.active_tab() {
                        tab.disk_missing.set(true);
                    }
                })
                .child(prims::ink("Missing")),
        )
        .child(
            view()
                .test_id("probe-mark-conflict")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    if let Some(tab) = conflict_state.active_tab() {
                        tab.conflict.set(true);
                    }
                })
                .child(prims::ink("Conflict")),
        )
        .child(text(move || format!("tabs:{}", tabs.get().len())))
        .child(when(
            move || has_conflict(&banner_state),
            move || conflict_banner(state.clone(), Language::English, |_| {}),
        ))
}

fn banner_actions(app: &Headless) -> Vec<&'static str> {
    [
        "conflict-compare",
        "conflict-keep-mine",
        "conflict-use-disk",
        "conflict-save-as",
        "conflict-close",
    ]
    .into_iter()
    .filter(|id| {
        app.screen()
            .count(&format!("id:{id}"))
            .expect("the action selector parses")
            > 0
    })
    .collect()
}

#[test]
fn a_deleted_file_banner_offers_no_disk_version_actions() {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<ConflictBannerProbe>());
    config.viewport = nsh_core::Size::new(Points(1_200.0), Points(800.0));
    let mut app = Headless::start(config).expect("start the conflict-banner probe");
    app.wait_for("id:probe-open-plan").expect("the probe");
    press_and_catch_up(&mut app, "id:probe-open-plan");
    app.wait_for("text:tabs:1").expect("the opened tab");

    press_and_catch_up(&mut app, "id:probe-mark-conflict");
    app.wait_for("id:conflict-banner")
        .expect("the changed-on-disk banner");
    assert_eq!(
        banner_actions(&app),
        [
            "conflict-compare",
            "conflict-keep-mine",
            "conflict-use-disk",
            "conflict-save-as"
        ],
        "a changed file keeps Compare and Use disk version"
    );

    press_and_catch_up(&mut app, "id:probe-mark-missing");
    app.wait_for("text:Moved or deleted on disk")
        .expect("the deleted-file label");
    assert_eq!(
        banner_actions(&app),
        ["conflict-keep-mine", "conflict-save-as", "conflict-close"],
        "a deleted file offers Save As, Keep mine and Close only"
    );
}
