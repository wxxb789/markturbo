use super::*;

#[component]
fn GuardProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active_tab().expect("the untitled tab");
    tab.text.set("Unsaved draft".into());
    tab.dirty.set(true);
    let presses = signal(0);
    let selection = state.guard;
    let document_state = state.clone();
    view()
        .w_full()
        .h(relative(1.0))
        .child(control("probe-close", &state, move |state| {
            presses.update(|count| *count += 1);
            state.request_close_tab(tab.id);
        }))
        .child(control("probe-consent", &state, |state| {
            state.show_bare_consent_for_test(
                crate::state::RequestKind::Review,
                "Consent disclosure",
            );
        }))
        .child(control("probe-consent-cancel", &state, |state| {
            state.cancel_review();
        }))
        .child(text(move || format!("Close presses: {}", presses.get())))
        .child(text(move || {
            match selection.get().map(|guard| guard.choice.get()) {
                Some(GuardChoice::Cancel) => "Guard selection: Cancel",
                Some(GuardChoice::Discard) => "Guard selection: Don't save",
                Some(_) => "Guard selection: not Cancel",
                None => "Guard closed",
            }
        }))
        .child(text(move || {
            document_state
                .active_tab()
                .map_or_else(|| "No active document".into(), |tab| tab.text.get())
        }))
        .child(overlay_layer(state, Language::English))
}

#[component]
fn GuardSaveFailureProbe() -> impl IntoElement {
    let directory = tempfile::tempdir().expect("save-failure fixture directory");
    let path = directory.path().join("draft.md");
    std::fs::write(&path, "Saved content").expect("write the save-failure fixture");

    let state = AppState::new();
    state.open_file(path.clone());
    let path_for_failure = path.clone();
    view()
        .w_full()
        .h(relative(1.0))
        .child(control("probe-close", &state, |state| {
            let tab = state.active_tab().expect("the opened document");
            tab.text.set("Edited content".into());
            tab.dirty.set(true);
            state.request_close_tab(tab.id);
        }))
        .child(control("probe-break-save", &state, move |_| {
            let _keep_directory = &directory;
            std::fs::remove_file(&path_for_failure).expect("remove the save destination");
            std::fs::create_dir(&path_for_failure).expect("replace it with a directory");
        }))
        .child(shell(state, Language::English, Layout::Wide))
}

#[component]
fn GuardDiscardProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    state.new_document();
    let tab = state.active_tab().expect("second tab");
    tab.dirty.set(true);
    view()
        .w_full()
        .h(relative(1.0))
        .child(control("probe-close", &state, move |state| {
            state.request_close_tab(tab.id);
        }))
        .child(shell(state, Language::English, Layout::Wide))
}

#[test]
fn discarding_a_guarded_tab_does_not_animate_the_editor_or_rail_removal() {
    use nsh_core::MountItem;
    use std::sync::mpsc;

    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<GuardDiscardProbe>().tokens(tokens::theme()),
    ))
    .expect("start the probe");
    app.wait_for("id:probe-close").expect("close control");
    press(&mut app, "probe-close");
    app.wait_for("id:guard-dont-save").expect("guard open");
    let watched: Vec<_> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter_map(|node| match node.test_id.as_deref() {
            Some("source-editor" | "sidebar-outside-row") => Some((node.id, node.test_id.unwrap())),
            _ => None,
        })
        .collect();
    let (send, receive) = mpsc::channel();
    app.observe(move |_, batch| {
        let mut deletes_animate = false;
        for item in &batch.items {
            match item {
                MountItem::LayoutAnimation(animation) => {
                    deletes_animate = animation.delete.is_some();
                }
                MountItem::Remove { id } | MountItem::Delete { id } => {
                    if let Some((_, name)) = watched.iter().find(|(node, _)| node == id) {
                        send.send((name.clone(), deletes_animate)).unwrap();
                    }
                }
                _ => {}
            }
        }
    });
    press(&mut app, "guard-dont-save");
    let removals: Vec<_> = receive.try_iter().collect();
    for expected in ["source-editor", "sidebar-outside-row"] {
        let relevant: Vec<_> = removals
            .iter()
            .filter(|(name, _)| name.as_ref() == expected)
            .collect();
        assert!(
            !relevant.is_empty() && relevant.iter().all(|(_, animated)| !animated),
            "{expected} must be removed without motion: {removals:?}"
        );
    }
}

fn open_guard() -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<GuardProbe>().tokens(tokens::theme()));
    config.environment.os = nsh_core::platform::Os::Windows;
    config.environment.idiom = nsh_core::platform::Idiom::Desktop;
    let mut app = Headless::start(config).expect("start the probe");
    app.wait_for("id:probe-close").expect("close control");
    // Headless does not focus an ordinary control on pointer press as Win32 does.
    app.press_key("tab").expect("focus the close control");
    press(&mut app, "probe-close");
    app.wait_for("id:guard-cancel").expect("guard open");
    assert!(app.screen().texts().contains(&"Close presses: 1"));
    app
}

#[test]
fn space_does_not_press_the_focused_control_behind_the_guard() {
    let mut app = open_guard();

    for key in ["space", "shift+space", "shift+enter"] {
        app.press_key(key).expect("press a consumed key");
        let screen = app.screen();
        assert!(screen.matches("id:guard-cancel").expect("selector"));
        assert!(
            screen.texts().contains(&"Close presses: 1"),
            "{key} activated the background close control"
        );
        assert!(
            screen.texts().contains(&"Guard selection: Cancel"),
            "{key} changed the guard selection"
        );
    }

    app.press_key("enter").expect("activate Cancel");
    assert!(app.screen().texts().contains(&"Guard closed"));
    assert!(
        app.screen().texts().contains(&"Close presses: 1"),
        "Enter activated the background close control"
    );
}

#[test]
fn shifted_keys_do_not_discard_the_unsaved_document() {
    let mut app = open_guard();
    app.press_key("shift+tab").expect("select Don't save");
    assert!(app.shows("Guard selection: Don't save"));

    for key in ["shift+space", "shift+enter"] {
        app.press_key(key).expect("press the shifted key");
        assert!(
            app.shows("Guard selection: Don't save"),
            "{key} changed the guard"
        );
        assert!(app.shows("Unsaved draft"), "{key} lost the unsaved text");
        assert!(
            app.shows("Close presses: 1"),
            "{key} pressed the background"
        );
    }

    app.press_key("enter").expect("activate Don't save");
    assert!(app.shows("Guard closed"));
    assert!(app.shows("No active document"));
}

#[test]
fn cancel_after_a_failed_guard_save_keeps_the_notice_and_geometry_during_exit() {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<GuardSaveFailureProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the failed-save probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the probe's window");
    app.wait_for("text:Saved content")
        .expect("the fixture document");

    press_and_catch_up(&mut app, "id:probe-close");
    app.wait_for("id:guard-save").expect("the close guard");
    press_and_catch_up(&mut app, "id:probe-break-save");
    press_and_catch_up(&mut app, "id:guard-save");
    let error =
        "Could not save this document, so it stays open. Check file permissions or try Save As….";
    app.wait_for(&format!("text:{error}"))
        .expect("the failed-save notice");

    let before_nodes = app.screen().layout_nodes();
    let before_notice = before_nodes
        .iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == error)
        })
        .expect("the failed-save row");
    let before_notice_bounds = before_notice.bounds;
    let before_card_bounds = node(&app, "guard-card").bounds;

    press_and_catch_up(&mut app, "id:guard-cancel");

    let after_nodes = app.screen().layout_nodes();
    let notice_row_unchanged = after_nodes.iter().any(|row| {
        row.text
            .as_ref()
            .is_some_and(|text| text.text.text == error)
            && row.bounds == before_notice_bounds
    });
    let card_geometry_unchanged = node(&app, "guard-card").bounds == before_card_bounds;
    assert!(
        notice_row_unchanged && card_geometry_unchanged,
        "Cancel must freeze the failed-save row and card geometry through the exit; row unchanged: {notice_row_unchanged}, card unchanged: {card_geometry_unchanged}"
    );
}

#[test]
fn system_theme_switch_updates_the_open_document_without_a_crossfade() {
    use std::sync::{Arc, Mutex};

    use nsh_core::{MountItem, platform::ColorScheme};

    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<WideProbe>().tokens(tokens::theme()));
    config.environment.color_scheme = ColorScheme::Light;
    config.environment.reduce_motion = false;
    let mut app = Headless::start(config).expect("start");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the Wide probe's viewport");
    app.wait_for("text:Describe the next release.")
        .expect("document text");
    let shell = node(&app, "shell").id;
    let first_update = Arc::new(Mutex::new(None));
    app.observe({
        let first_update = first_update.clone();
        move |_, batch| {
            for item in &batch.items {
                if let MountItem::ViewStyle { id, style } = item
                    && *id == shell
                {
                    first_update
                        .lock()
                        .unwrap()
                        .get_or_insert((style.background_color, style.transition.is_some()));
                }
            }
        }
    });
    app.set_environment("system appearance becomes dark", |env| {
        env.color_scheme = ColorScheme::Dark;
    })
    .expect("report OS appearance");
    assert_eq!(
        *first_update.lock().unwrap(),
        Some((tokens::DARK.room, false)),
        "the first shell color update must be the dark ground without a native transition"
    );
}

/// A layer close returns the keyboard to the layer still open, else to
/// the source editor when the pane mounts it, else to the document view;
/// the pane never changes (contract amendment 5).
#[test]
fn a_close_hands_focus_to_the_layer_left_open_or_the_document() {
    let mut app = start(nsh_testing::windowed_root::<WideProbe>(), 1440.0);

    // Preview: the palette closes onto the document view, not the editor.
    press(&mut app, "probe-preview");
    app.wait_for("id:preview-column").expect("the preview");
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", std::time::Duration::from_secs(5))
        .expect("the palette closes");
    app.wait_for("text:/focus: Document/")
        .expect("the document view took the keyboard");
    assert!(
        app.screen().matches("id:preview-column").expect("selector"),
        "the pane never switched to Source"
    );

    // The contract's Escape order puts the guard above the palette even
    // though the palette's binding registered last: the first Escape
    // cancels the guard and hands the keyboard to the palette, the
    // second closes the palette.
    press(&mut app, "probe-source");
    press(&mut app, "probe-dirty");
    press(&mut app, "probe-guard");
    app.wait_for("id:guard-card").expect("the guard");
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("escape").expect("cancel the guard first");
    app.wait_for_gone("id:guard-card", std::time::Duration::from_secs(5))
        .expect("the guard closes");
    app.wait_for("text:focus: Palette")
        .expect("the palette under the guard took the keyboard");
    assert!(
        app.screen().matches("id:palette-input").expect("selector"),
        "the palette under the guard stays open"
    );
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", std::time::Duration::from_secs(5))
        .expect("the palette closes");
    app.wait_for("text:focus: Editor")
        .expect("the editor took the keyboard");

    // Escape closes the title menu and returns the keyboard where the
    // next key lands: in the source editor.
    press(&mut app, "title-settings");
    app.wait_for("id:title-menu").expect("the title menu");
    app.press_key("escape").expect("close the title menu");
    app.wait_for_gone("id:title-menu", std::time::Duration::from_secs(5))
        .expect("the menu closes");
    app.press_key("z").expect("type after the menu closed");
    app.wait_for("id:source-editor >> text:/z/")
        .expect("the keystroke landed in the editor");

    // A press on the scrim outside the menu closes it through the same
    // path as Escape, so the keyboard returns to the editor too.
    press(&mut app, "probe-forget-focus");
    press(&mut app, "title-settings");
    app.wait_for("id:title-menu").expect("the title menu again");
    press(&mut app, "title-menu-scrim");
    app.wait_for_gone("id:title-menu", std::time::Duration::from_secs(5))
        .expect("the outside press closes the menu");
    app.wait_for("text:focus: Editor")
        .expect("the click-away handed the keyboard back to the editor");
    app.press_key("q").expect("type after the outside press");
    app.wait_for("id:source-editor >> text:/q/")
        .expect("the keystroke landed in the editor");

    // The palette over the comparison: its close hands Compare back.
    let mut app = conflict_probe();
    press_and_catch_up(&mut app, "id:conflict-compare");
    app.wait_for("id:conflict-previous")
        .expect("the comparison");
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("escape").expect("close the palette");
    app.wait_for_gone("id:palette", std::time::Duration::from_secs(5))
        .expect("the palette closes");
    app.wait_for("text:focus: Compare")
        .expect("the comparison took the keyboard");
    assert!(
        app.screen()
            .matches("id:conflict-previous")
            .expect("selector"),
        "the comparison below stays open"
    );
}

/// A rail switch to a tab whose pane is Preview or Web focuses that
/// tab's document view: the retry waits for the new subtree instead of
/// focusing the ref it replaces.
#[test]
fn a_tab_switch_focuses_the_new_tabs_document_view() {
    let mut app = file_probe();
    // The file tab (id 2) becomes Preview; the untitled tab (id 1)
    // takes the keyboard; switching back must focus the file tab's
    // document view, not the untitled one it replaces.
    press(&mut app, "probe-preview");
    app.wait_for("id:preview-column").expect("the preview");
    press(&mut app, "probe-rail-switch");
    app.wait_for("text:focus: Editor")
        .expect("the untitled editor took the keyboard");
    press(&mut app, "probe-rail-switch");
    app.wait_for("text:focus: Document(2)")
        .expect("the switched-to tab's document view took the keyboard");
    assert!(
        app.screen().matches("id:preview-column").expect("selector"),
        "the pane stays Preview"
    );

    // The same for a Web pane.
    press(&mut app, "probe-web");
    app.wait_for("id:web-pane").expect("the web pane");
    press(&mut app, "probe-rail-switch");
    app.wait_for("text:focus: Editor")
        .expect("the untitled editor took the keyboard");
    press(&mut app, "probe-rail-switch");
    app.wait_for("text:focus: Document(2)")
        .expect("the web tab's document view took the keyboard");
    assert!(
        app.screen().matches("id:web-pane").expect("selector"),
        "the pane stays Web"
    );
}

#[test]
fn reopening_a_fading_modal_preserves_the_sampled_opacity_scale_and_rise() {
    use nsh_core::{
        MountItem,
        animation::{AnimationOp, Animator},
    };

    let mut jumps = Vec::new();
    for (open, close, layer, card) in [
        (
            "probe-close",
            "guard-cancel",
            "guard-layer",
            "guard-motion-card",
        ),
        (
            "probe-consent",
            "probe-consent-cancel",
            "consent-layer",
            "consent-motion-card",
        ),
    ] {
        let mut config =
            EngineConfig::new(nsh_testing::windowed_root::<GuardProbe>().tokens(tokens::theme()));
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the probe");
        app.wait_for(&format!("id:{open}")).expect("open control");
        let batches = capture_batches(&mut app);
        press_and_catch_up(&mut app, &format!("id:{open}"));
        let entry: Vec<_> = batches.try_iter().flatten().collect();
        let layer_id = node(&app, layer).id;
        let card_id = node(&app, card).id;
        let opacity = binding_nodes(&entry, layer_id)[0];
        let [scale, rise] = binding_nodes(&entry, card_id)
            .try_into()
            .expect("two transforms");

        // Headless reports style targets, so sample the renderer's graph.
        let mut animator = Animator::default();
        animator.apply(&MountItem::Animation(AnimationOp::CreateValue {
            node: opacity,
            value: 0.0,
        }));
        for item in &entry {
            animator.apply(item);
        }
        animator.tick(0.0);
        animator.tick(0.04);
        press_and_catch_up(&mut app, &format!("id:{close}"));
        for item in batches.try_iter().flatten() {
            animator.apply(&item);
        }
        animator.tick(0.08);
        let sample = |animator: &Animator| [opacity, scale, rise].map(|node| animator.value(node));
        let exit = sample(&animator);
        assert!(
            (0.05..0.90).contains(&exit[0]),
            "{layer}: expected mid-fade, got {exit:?}"
        );

        press_and_catch_up(&mut app, &format!("id:{open}"));
        for item in batches.try_iter().flatten() {
            animator.apply(&item);
        }
        animator.tick(0.08);
        let reopen = sample(&animator);
        if layer_id != node(&app, layer).id
            || card_id != node(&app, card).id
            || exit.iter().zip(reopen).any(|(a, b)| (a - b).abs() > 0.001)
        {
            jumps.push(format!("{layer}: {exit:?} to {reopen:?}"));
        }
    }
    assert!(jumps.is_empty(), "modals jumped on reopen: {jumps:?}");
}
