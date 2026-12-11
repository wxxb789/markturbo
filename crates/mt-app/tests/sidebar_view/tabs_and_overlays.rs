use super::*;

#[test]
fn opening_settings_settles_a_captured_divider_drag() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    let dx = -0.3 * stage_width(&app);
    app.drag_and_hold(DIVIDER, point(px(dx), px(0.0)), DragOptions::default())
        .expect("drag Edit to 0.7");
    assert_stop(&app, 0.7);
    app.press_key("mod+,")
        .expect("open Settings without releasing the pointer");
    app.wait_for("id:settings-page")
        .expect("the stage unmounts");
    app.drop_held()
        .expect("lift the pointer after the stage went away");
    app.press_key("escape").expect("close Settings");
    app.wait_for(DIVIDER).expect("the divider returns");
    finish_camera(&mut app);
    assert_stop(&app, 0.5);
    assert_view(&app, SPLIT);
}

#[test]
fn save_as_keeps_the_tab_switchable_until_the_tree_is_refreshed() {
    let fixture = Fixture::notes();
    let root = fixture.dir.path().join("workspace");
    let destination = root.join("saved.md");
    let release = fixture.dir.path().join("release-refresh");
    let mut app = fixture.start_in(WIDE);
    let notes = "id:sidebar-tree >> role:button[notes.md]";
    app.wait_for(notes).expect("the workspace's initial tree");
    mt_app::test_vault::gate_read(&root, &release);
    app.press_key("mod+n").expect("new draft");
    wait_for_title(&mut app, "Untitled 1");
    app.type_text("label:Markdown source", "# New file")
        .expect("edit draft");
    app.on_pick_save_path(Some(destination))
        .expect("save into the workspace");
    app.press_key("mod+shift+s").expect("Save As");
    wait_for_title(&mut app, "saved.md");
    let temporary = "role:button[saved.md]";
    app.wait_for(temporary)
        .expect("the saved tab must have a sidebar row before the tree refresh");
    assert_row(&app, temporary, "sidebar-outside-row");
    app.press(notes)
        .expect("switch away from the newly saved tab");
    app.press(temporary)
        .expect("switch back to the saved tab in one click");
    wait_for_title(&mut app, "saved.md");
    std::fs::write(&release, "go").expect("release the tree refresh");
    app.wait_for("id:sidebar-tree >> role:button[saved.md]")
        .expect("Save As refreshes the tree");
    assert_eq!(
        app.screen().count(temporary).unwrap(),
        1,
        "the tab now has only its tree row"
    );
}

#[test]
fn a_second_quick_open_of_one_file_reuses_its_tab() {
    let fixture = Fixture::notes();
    let root = fixture.dir.path().join("workspace");
    let slow = fixture.write("workspace/slow.md", "# Slow\n");
    let first_release = fixture.dir.path().join("release-first");
    let second_release = fixture.dir.path().join("release-second");
    let mut app = fixture.start_in(WIDE);
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    app.on_pick_paths(vec![root])
        .expect("choose the workspace in the picker");
    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-open-folder")
        .expect("open the workspace");
    let row = "id:sidebar-tree >> role:button[slow.md]";
    app.wait_for(row).expect("the slow file in the tree");

    mt_app::test_vault::gate_reads(&slow, [first_release.clone(), second_release.clone()]);
    app.press(row).expect("the first open starts a read");
    app.press(row)
        .expect("the second open starts before the first lands");
    support::wait_for_marker(
        &mut app,
        "both reads reach the gate",
        Duration::from_secs(5),
        |_| mt_app::test_vault::gate_reads_started(&slow) == 2,
    );

    std::fs::write(&first_release, "go").expect("release the first read");
    wait_for_title(&mut app, "slow.md");
    std::fs::write(&second_release, "go").expect("release the second read");
    support::wait_for_marker(
        &mut app,
        "the late read focuses the existing tab",
        Duration::from_secs(10),
        |_| mt_app::test_vault::duplicate_open_focused(&slow),
    );

    app.press_key("mod+b").expect("collapse the sidebar");
    wait_for_sidebar_width(&mut app, COLLAPSED);
    // The strip gives every open tab one tick.
    assert_eq!(
        app.screen().count("id:sidebar-strip >> id:rail-file-row"),
        Ok(2),
        "notes.md and slow.md are the only tabs"
    );
}

#[test]
fn recovery_and_conflict_actions_remain_visible_in_full_preview() {
    use mt_core::{
        document::io,
        recovery::{RecoveryCheckpoint, RecoveryKey, RecoveryMetadata, RecoveryStore},
    };

    let fixture = Fixture::notes();
    let notes = fixture.dir.path().join("workspace/notes.md");
    if cfg!(windows) {
        let draft = fixture.write("workspace/draft.md", "# On disk\n");
        let loaded = io::load(&draft).expect("load the recovery fixture");
        let (store, _) = RecoveryStore::open().expect("open recovery storage");
        store
            .checkpoint(
                &RecoveryCheckpoint {
                    key: RecoveryKey::for_path(&loaded.path),
                    text: "# From recovery\n".to_owned(),
                    metadata: RecoveryMetadata::from_loaded_file(&loaded),
                    revision: None,
                },
                &HashSet::new(),
            )
            .expect("seed a recovery record");
    }
    let mut app = fixture.start_in(WIDE);
    if cfg!(windows) {
        app.wait_for("id:recovery-restore-0")
            .expect("recovery is offered in Edit");
    }
    step_view(&mut app);
    step_view(&mut app);
    assert_view(&app, PREVIEW);
    std::fs::write(&notes, "# Changed externally\n").expect("replace the document on disk");
    app.press_key("mod+s")
        .expect("detect the disk conflict from Preview");
    for viewport in [WIDE, NARROW] {
        app.set_viewport(viewport)
            .expect("resize the visible window");
        app.wait_until("the stage reaches the requested viewport", WAIT, |screen| {
            node(screen, "workspace").is_some_and(|node| node.bounds.size.width == viewport.width)
        })
        .expect("resize workspace");
        let actions = [
            "conflict-compare",
            "conflict-keep-mine",
            "conflict-use-disk",
            "conflict-save-as",
        ];
        let recovery: &[&str] = if cfg!(windows) {
            &["recovery-restore-0", "recovery-discard-0"]
        } else {
            &[]
        };
        for id in actions.into_iter().chain(recovery.iter().copied()) {
            let selector = format!("id:{id}");
            app.wait_for(&selector)
                .expect("the action remains visible in full Preview");
            let screen = app.screen();
            // Count all laid-out nodes, including a clipped source clone
            // that a visible-only selector would miss.
            let layout = screen.layout_nodes();
            let mut mounted = layout
                .iter()
                .filter(|node| node.test_id.as_deref() == Some(id));
            let action = mounted.next().expect("the banner action is mounted");
            assert!(
                mounted.next().is_none(),
                "{id} has a duplicate mount at {} px",
                viewport.width.0
            );
            assert_eq!(
                screen
                    .press_target(&selector)
                    .expect("unscoped action selector"),
                Some(action.id),
                "{id} is pressable in Preview"
            );
        }
    }
    app.press("id:conflict-compare")
        .expect("compare from narrow Preview");
    app.wait_for("id:conflict-previous")
        .expect("the comparison opens");
}

#[test]
fn escape_from_context_focuses_the_live_full_preview() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    step_view(&mut app);
    step_view(&mut app);
    app.press("id:title-file")
        .expect("open Context over Preview");
    app.wait_for("id:context-field")
        .expect("Context occupies the dock");
    app.clear_commands();
    app.press_key("escape").expect("close Context");
    app.wait_until("focus was sent to the live reading view", WAIT, |screen| {
        let Ok(reading) = screen.id("id:stage-dock >> id:preview-column") else {
            return false;
        };
        screen
            .commands()
            .iter()
            .any(|(id, command)| *id == reading && matches!(command, Command::Focus))
    })
    .expect("closing Context returns focus to the mounted Preview");
}

#[test]
fn split_web_keeps_the_same_webview_in_preview_and_on_the_way_out() {
    let fixture = Fixture::notes();
    let (mut app, trace) = traced_document(&fixture, false);
    step_view(&mut app);
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-web")
        .expect("use the Web renderer in Split");
    app.wait_for("id:web-view")
        .expect("the WebView has mounted");
    let web = app.screen().id("id:web-view").unwrap();
    step_view(&mut app);
    assert_view(&app, PREVIEW);
    assert_eq!(
        app.screen().id("id:web-view").unwrap(),
        web,
        "Split to Preview keeps the same WebView"
    );
    cycle_without_advancing(&mut app, &trace);
    support::advance(&mut app, Duration::from_millis(32)).expect("advance into the exit");
    assert!(divider_x(&app) < stage_width(&app));
    assert_eq!(
        app.screen().id("id:web-view").unwrap(),
        web,
        "the outgoing screen keeps the Web renderer"
    );
}

#[test]
fn leaving_narrow_through_settings_discards_the_invisible_sidebar_overlay() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(NARROW);
    app.press_key("mod+b").expect("open the narrow overlay");
    app.wait_for("id:sidebar-panel").expect("the overlay opens");
    app.press_key("mod+,").expect("open Settings over it");
    app.wait_for("id:settings-page")
        .expect("Settings replaces the workspace");
    app.set_viewport(WIDE).expect("widen the Settings window");
    app.wait_until("wide Settings window", WAIT, |screen| {
        node(screen, "shell").is_some_and(|node| node.bounds.size.width == WIDE.width)
    })
    .expect("the layout is no longer Narrow");
    app.press_key("escape")
        .expect("close Settings with one Escape");
    app.wait_for_gone("id:settings-page", WAIT)
        .expect("the invisible overlay must not eat Escape");
    app.set_viewport(NARROW).expect("narrow the window again");
    wait_for_sidebar_width(&mut app, COLLAPSED);
    assert!(
        node(app.screen(), "sidebar-panel").is_none(),
        "the old overlay must not reopen"
    );
}

#[test]
fn one_escape_closes_settings_over_the_narrow_sidebar_overlay() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(NARROW);
    app.press_key("mod+b").expect("open the narrow overlay");
    app.wait_for("id:sidebar-panel").expect("the overlay opens");
    app.press_key("mod+,").expect("open Settings over it");
    app.wait_for("id:settings-page")
        .expect("Settings replaces the workspace");
    app.press_key("escape")
        .expect("the first Escape closes the visible Settings");
    app.wait_for_gone("id:settings-page", WAIT)
        .expect("one Escape closes Settings, not the invisible overlay");

    // The palette is the rail's other transient layer over the workspace.
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.press_key("mod+,").expect("open Settings over it");
    app.wait_for("id:settings-page")
        .expect("Settings replaces the workspace");
    app.press_key("escape")
        .expect("the first Escape closes the visible Settings");
    app.wait_for_gone("id:settings-page", WAIT)
        .expect("one Escape closes Settings, not the invisible palette");
}

#[test]
fn every_open_tab_is_one_click_away_with_the_sidebar_expanded() {
    let fixture = Fixture::new("external/outside.md", "# Outside\n");
    let inside = fixture.write("workspace/inside.md", "# Inside\n");
    let mut app = fixture.start_in(WIDE);
    wait_for_title(&mut app, "outside.md");
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    app.on_pick_paths(vec![inside.parent().expect("workspace root").to_path_buf()])
        .expect("choose the workspace in the picker");
    app.press("id:title-settings").expect("open the title menu");
    app.press("id:title-menu-open-folder")
        .expect("open the workspace");
    app.wait_for("id:sidebar-tree >> role:button[inside.md]")
        .expect("the chosen workspace is in the tree");
    app.press_key("mod+n").expect("open an untitled draft");
    wait_for_title(&mut app, "Untitled 1");

    app.wait_for("id:sidebar-outside >> text:Outside folder")
        .expect("the outside folder group");
    for (group, id) in [
        ("sidebar-outside", "sidebar-outside-row"),
        ("sidebar-strip", "rail-file-row"),
    ] {
        if group == "sidebar-strip" {
            app.press_key("mod+b").expect("collapse to the strip");
            wait_for_sidebar_width(&mut app, COLLAPSED);
        }
        for title in ["outside.md", "Untitled 1"] {
            let selector = format!("id:{group} >> role:button[{title}]");
            assert_row(&app, &selector, id);
            assert!(!title_is(app.screen(), title), "{title} is not active yet");
            app.press(&selector)
                .expect("one press switches to the open tab");
            wait_for_title(&mut app, title);
        }
    }
}
