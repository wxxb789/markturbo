use super::*;

#[component]
fn StatusSettingsProbe() -> impl IntoElement {
    let directory = tempfile::tempdir().expect("status fixture directory");
    let path = directory.path().join("status-save.md");
    std::fs::write(&path, "# Saved status\n").expect("write status fixture");
    let state = AppState::new();
    state.open_file(path);
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(control("probe-save", &state, move |state| {
            std::fs::metadata(directory.path()).expect("status fixture remains available");
            state.save_active();
        }))
        .child(control("probe-settings-close", &state, |state| {
            state.settings_open.set(false);
        }))
        .child(shell(state, Language::English, Layout::Wide))
}

fn status_settings_app() -> Headless {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<StatusSettingsProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config.environment.reduce_motion = false;
    let mut app = Headless::start(config).expect("start the status-settings probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the status probe's window");
    app.wait_for("label:Markdown source")
        .expect("the saved document");
    app
}

#[component]
fn RoutedStatusProbe() -> impl IntoElement {
    use crate::state::{StatusKind, StatusSurface};
    let state = AppState::new();
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            view()
                .flex_row()
                .child(control("status-editor", &state, |state| {
                    state.notify_held("Waiting for the editor")
                }))
                .child(control("status-review", &state, |state| {
                    state.review_open.set(true);
                    state.notify_at(StatusSurface::Review, StatusKind::Error, "Review failed");
                }))
                .child(control("status-settings", &state, |state| {
                    state.settings_open.set(true);
                    state.notify_at(
                        StatusSurface::Settings,
                        StatusKind::Success,
                        "Settings saved",
                    );
                }))
                .child(control("status-review-bytes", &state, |state| {
                    state.notify_count_at(
                        StatusSurface::Review,
                        StatusKind::Success,
                        "Sent ",
                        "120 B",
                    );
                })),
        )
        .child(shell(state, Language::English, Layout::Wide))
}

#[component]
fn ReviewStatusRowProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    state.review_open.set(true);
    state.review_view.set(Some(crate::state::ReviewView {
        sections: vec![crate::state::ReviewSection {
            title: "Intent".to_owned(),
            items: vec!["The document's intent".to_owned()],
        }],
        ..crate::state::ReviewView::default()
    }));
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            view()
                .flex_row()
                .child(control("review-status-message", &state, |state| {
                    state.notify_at(
                        crate::state::StatusSurface::Review,
                        crate::state::StatusKind::Info,
                        "Review status",
                    );
                }))
                .child(control("review-status-clear", &state, |state| {
                    state.status.set(Default::default());
                }))
                .child(control("revision-start", &state, |state| {
                    if let Some(tab_id) = state.active.get() {
                        state.arm_request_for_test(crate::state::RequestKind::Revision, tab_id);
                    }
                    state.notify_count_at(
                        crate::state::StatusSurface::Review,
                        crate::state::StatusKind::Success,
                        "Sent ",
                        "120 B",
                    );
                }))
                .child(control("revision-ready", &state, |state| {
                    state
                        .revision_hunks
                        .set(vec![crate::state::RevisionHunkView {
                            ordinal: 0,
                            change_id: 0,
                            rationale: "Clarify the sentence".to_owned(),
                            before: "Draft".to_owned(),
                            after: "Revised draft".to_owned(),
                            accepted: signal(false),
                        }]);
                    if let Some(tab_id) = state.active.get() {
                        state.finish_request_for_test(crate::state::RequestKind::Revision, tab_id);
                    }
                })),
        )
        .child(shell(state, Language::English, Layout::Wide))
}

fn routed_status_app() -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<RoutedStatusProbe>());
    config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
    let mut app = Headless::start(config).expect("status surfaces");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app
}

#[test]
fn status_stays_with_its_surface() {
    let mut app = routed_status_app();
    for (control, selector, message) in [
        (
            "status-editor",
            "id:column >> text:Waiting for the editor",
            "text:Waiting for the editor",
        ),
        (
            "status-review",
            "id:field >> text:Review failed",
            "text:Review failed",
        ),
        (
            "status-settings",
            "id:settings-page >> text:Settings saved",
            "text:Settings saved",
        ),
    ] {
        app.press(&format!("id:{control}")).expect(control);
        app.wait_for(selector).expect(selector);
        assert_eq!(app.screen().count(message).expect(message), 1);
        assert_eq!(
            app.screen()
                .span_style(selector)
                .expect(selector)
                .font_family
                .expect(selector)
                .name()
                .as_ref(),
            tokens::FONT_UI,
            "{selector}"
        );
    }
}

#[test]
fn status_only_errors_use_danger() {
    let mut app = routed_status_app();
    for (control, selector, expected) in [
        (
            "status-editor",
            "text:Waiting for the editor",
            tokens::LIGHT.ink_rest,
        ),
        ("status-review", "text:Review failed", tokens::LIGHT.danger),
        (
            "status-settings",
            "text:Settings saved",
            tokens::LIGHT.ink_rest,
        ),
    ] {
        app.press(&format!("id:{control}")).expect(control);
        app.wait_for(selector).expect(selector);
        assert_eq!(
            app.screen().span_style(selector).expect(selector).color,
            expected
        );
    }
}

#[test]
fn status_byte_counts_use_the_mono_family() {
    let mut app = routed_status_app();
    app.press("id:status-review")
        .expect("open the review field");
    app.press("id:status-review-bytes")
        .expect("show sent bytes");
    let line = "text:Sent 120 B";
    app.wait_for(line).expect(line);
    assert_eq!(
        app.screen()
            .span_style(line)
            .expect(line)
            .font_family
            .expect("the status message font")
            .name()
            .as_ref(),
        tokens::FONT_UI
    );
    let count = "text:120 B";
    assert_eq!(
        app.screen()
            .span_style(count)
            .expect(count)
            .font_family
            .expect("the status count font")
            .name()
            .as_ref(),
        tokens::FONT_SOURCE
    );
}

#[test]
fn review_status_reserves_its_row_without_a_message() {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<ReviewStatusRowProbe>().tokens(tokens::theme()),
    );
    config.environment.color_scheme = nsh_core::platform::ColorScheme::Light;
    let mut app = Headless::start(config).expect("Review status row");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    app.wait_for("id:review-intent")
        .expect("Review body without a message");
    let empty_y = node(&app, "review-intent").bounds.origin.y.0;

    press(&mut app, "review-status-message");
    app.wait_for("text:Review status")
        .expect("Review status message");
    let message_y = node(&app, "review-intent").bounds.origin.y.0;

    press(&mut app, "review-status-clear");
    app.wait_for_gone("text:Review status", std::time::Duration::from_secs(2))
        .expect("cleared Review status message");
    let cleared_y = node(&app, "review-intent").bounds.origin.y.0;
    assert!(
        (empty_y - message_y).abs() <= 0.5 && (empty_y - cleared_y).abs() <= 0.5,
        "Review keeps its status row reserved: empty={empty_y}, message={message_y}, cleared={cleared_y}"
    );
}

#[test]
fn revision_receipt_and_body_position_survive_the_proposal_arrival() {
    let config = EngineConfig::new(
        nsh_testing::windowed_root::<ReviewStatusRowProbe>().tokens(tokens::theme()),
    );
    let mut app = Headless::start(config).expect("Review status row");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("wide viewport");
    let receipt = "id:field >> id:status >> text:Sent 120 B";
    app.press("id:revision-start").expect("start the request");
    app.wait_for(receipt).expect("receipt during the request");
    let busy_y = node(&app, "revision-field").bounds.origin.y.0;

    app.press("id:revision-ready")
        .expect("deliver the proposal");
    app.wait_for_gone("id:revision-cancel", Duration::from_secs(2))
        .expect("the request has finished");
    let ready = node(&app, "revision-field").bounds;
    let field = node(&app, "field").bounds;
    let ready_y = ready.origin.y.0;
    let ready_bottom = ready_y + ready.size.height.0;
    let field_bottom = field.origin.y.0 + field.size.height.0;
    assert!(
        app.screen().matches(receipt).expect("receipt selector")
            && (busy_y - ready_y).abs() <= 0.5
            && ready_bottom <= field_bottom + 0.5,
        "the proposal keeps the receipt and fits without moving: busy={busy_y}, ready={ready:?}, field={field:?}"
    );
}

fn return_from_settings(
    app: &mut Headless,
    batches: &std::sync::mpsc::Receiver<Vec<nsh_core::MountItem>>,
) -> Vec<nsh_core::MountItem> {
    press_and_catch_up(app, "id:title-settings");
    app.wait_for("id:title-menu-settings")
        .expect("the Settings menu item");
    press_and_catch_up(app, "id:title-menu-settings");
    app.wait_for("id:settings-close")
        .expect("the Settings close control");
    let _ = batches.try_iter().count();
    press_and_catch_up(app, "id:probe-settings-close");
    app.catch_up();
    batches.try_iter().flatten().collect()
}

fn save_status(app: &mut Headless) {
    press_and_catch_up(app, "id:probe-save");
    app.wait_for("text:Saved status-save.md")
        .expect("the save status");
    app.next_frame(std::time::Duration::from_millis(16))
        .expect("start the status timers");
}

fn status_animation_starts(items: &[nsh_core::MountItem]) -> (bool, bool) {
    let entry = items.iter().any(|item| {
        matches!(
            item,
            nsh_core::MountItem::Animation(nsh_core::animation::AnimationOp::Start {
                driver: nsh_core::animation::Driver::Timing { to: 1.0, .. },
                ..
            })
        )
    });
    let exit = items.iter().any(|item| {
        matches!(
            item,
            nsh_core::MountItem::Animation(nsh_core::animation::AnimationOp::Start {
                driver: nsh_core::animation::Driver::Timing {
                    to: 0.0,
                    duration_ms,
                    ..
                },
                ..
            }) if *duration_ms == motion::EXIT_MS
        )
    });
    (entry, exit)
}

#[test]
fn saving_status_survives_settings_remount_during_hold_and_exit() {
    let mut app = status_settings_app();
    let batches = capture_batches(&mut app);
    let saved = "Saved status-save.md";

    save_status(&mut app);
    app.wait(std::time::Duration::from_millis(
        motion::ENTER_MS as u64 + 32,
    ))
    .expect("finish the status entry");
    assert!(app.screen().shows(saved));

    let visible_return = return_from_settings(&mut app, &batches);
    let (visible_replayed, _) = status_animation_starts(&visible_return);
    let visible_status_returned = app.screen().shows(saved);
    app.wait(std::time::Duration::from_millis(
        motion::STATUS_HOLD_MS + motion::EXIT_MS as u64 + 64,
    ))
    .expect("reach the original status deadline");
    let visible_deadline_preserved = !app.screen().shows(saved);

    save_status(&mut app);
    app.wait(std::time::Duration::from_millis(
        motion::STATUS_HOLD_MS + motion::ENTER_MS as u64 + motion::EXIT_MS as u64 / 2,
    ))
    .expect("reach the status exit");
    let exit_batches: Vec<_> = batches.try_iter().flatten().collect();
    let (_, reached_fade) = status_animation_starts(&exit_batches);
    let fading_status_visible = app.screen().shows(saved);

    let fading_return = return_from_settings(&mut app, &batches);
    let (fading_replayed, _) = status_animation_starts(&fading_return);
    let fading_status_returned = app.screen().shows(saved);
    app.wait(std::time::Duration::from_millis(
        motion::EXIT_MS as u64 + 32,
    ))
    .expect("finish the original status exit");
    let fading_deadline_preserved = !app.screen().shows(saved);

    assert!(
        visible_status_returned
            && !visible_replayed
            && visible_deadline_preserved
            && reached_fade
            && fading_status_visible
            && fading_status_returned
            && !fading_replayed
            && fading_deadline_preserved,
        "visible return={visible_status_returned}, visible replayed={visible_replayed}, visible deadline={visible_deadline_preserved}, reached fade={reached_fade}, fading visible={fading_status_visible}, fading return={fading_status_returned}, fading replayed={fading_replayed}, fading deadline={fading_deadline_preserved}"
    );
}
