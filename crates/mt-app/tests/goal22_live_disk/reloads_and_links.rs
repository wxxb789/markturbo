use super::*;

#[test]
fn a_blocked_watch_registration_does_not_freeze_the_ui() {
    let fixture = support::AppFixture::new();
    let document_dir = tempfile::tempdir().expect("document dir");
    let path = document_dir.path().join("dropped.md");
    std::fs::write(&path, "# Dropped\n").expect("write dropped.md");
    let release = fixture.config().join("release-watch-registration");
    let document_root = std::path::absolute(document_dir.path()).expect("absolute document dir");
    mt_core::test_probe::gate_watch_registration(&document_root, &release);

    let mut app = start(&fixture, None);
    app.drop_files("id:shell", vec![file_uri(&path)])
        .expect("drop the document");
    app.wait_for("text:# Dropped")
        .expect("the document opens while the watch is being registered");
    wait_for_marker(
        &mut app,
        "the watch registration to reach its gate",
        Duration::from_secs(20),
        |_| mt_core::test_probe::watch_registration_reached(&document_root),
    );

    // The worker is parked inside the registration; the UI still answers.
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input")
        .expect("the palette opens while the registration is blocked");
    app.press_key("escape").expect("close the palette");

    // Let the released registration land, then write: only the live watch
    // answers, so this also proves the registration completed.
    std::fs::write(&release, b"").expect("release the registration");
    pump_for(&mut app, Duration::from_millis(2_000));
    std::fs::write(&path, "# External\n").expect("external write");
    wait_for_text(
        &mut app,
        "# External",
        "the reload only a live watch can raise",
    );
}

#[test]
fn a_renamed_parent_directory_tab_moves_to_outside_folder() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::create_dir(workspace.path().join("drafts")).expect("create drafts");
    std::fs::write(workspace.path().join("drafts/plan.md"), "# Draft plan\n")
        .expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "drafts/plan.md");
    app.wait_for("text:# Draft plan").expect("the document");

    std::fs::rename(
        workspace.path().join("drafts"),
        workspace.path().join("archive"),
    )
    .expect("rename drafts");
    wait_for_text(&mut app, "Moved or deleted on disk", "the missing banner");
    wait_for_marker(
        &mut app,
        "the tab under the renamed directory in Outside folder",
        Duration::from_secs(20),
        |screen| {
            screen
                .matches("id:sidebar-outside >> id:sidebar-outside-row")
                .unwrap_or(false)
        },
    );
    assert_eq!(
        app.screen().count("id:sidebar-unlisted").expect("selector"),
        0,
        "a missing tab is not in Unlisted: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_save_as_scan_never_overwrites_a_newer_watcher_scan() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(workspace.path().join("plan.md"), "# Plan\n").expect("write plan.md");
    let root = std::path::absolute(workspace.path()).expect("absolute root");
    let release = fixture.config().join("release-save-as-scan");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.wait_for("text:# Plan").expect("the document");
    wait_for_marker(
        &mut app,
        "the file's tree row",
        Duration::from_secs(20),
        |screen| tree_lists(screen, "plan.md"),
    );

    // The Save As scan reads the folder and parks before committing.
    mt_app::test_vault::gate_commit(&root, &release);
    app.press_key("mod+n").expect("new draft");
    app.type_text(EDITOR, "# Saved later")
        .expect("edit the draft");
    app.on_pick_save_path(Some(root.join("saved.md")))
        .expect("save into the workspace");
    app.press_key("mod+shift+s").expect("Save As");
    wait_for_marker(
        &mut app,
        "the Save As scan to reach its commit",
        Duration::from_secs(20),
        |_| mt_app::test_vault::commit_gate_reached(&root),
    );

    // A newer watcher scan commits while the Save As scan waits.
    std::fs::write(workspace.path().join("appeared.md"), "# Appeared\n").expect("create a file");
    wait_for_marker(
        &mut app,
        "the watcher's tree lists the new file",
        Duration::from_secs(20),
        |screen| tree_lists(screen, "appeared.md"),
    );

    // The older Save As scan's commit must not remove it again.
    std::fs::write(&release, b"").expect("let the Save As scan commit");
    pump_for(&mut app, Duration::from_millis(800));
    assert!(
        tree_lists(app.screen(), "appeared.md"),
        "the older Save As scan never overwrites the newer tree: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_retargeted_link_back_to_its_baseline_closes_the_comparison() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let first = tempfile::tempdir().expect("first target dir");
    let second = tempfile::tempdir().expect("second target dir");
    let target_one = first.path().join("target.md");
    std::fs::write(&target_one, "# Target one\n").expect("write the first target");
    let target_two = second.path().join("target.md");
    std::fs::write(&target_two, "# Target two\n").expect("write the second target");
    let link = workspace.path().join("link.md");
    if let Err(error) = symlink_file(&target_one, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "link.md");
    app.wait_for("text:# Target one")
        .expect("the linked document is open");
    app.type_text(EDITOR, "\nLocal edit.")
        .expect("edit the buffer");

    // Retarget to B: the conflict goes up and the comparison reads B.
    std::fs::remove_file(&link).expect("unlink");
    symlink_file(&target_two, &link).expect("retarget the link");
    wait_for_text(&mut app, "Changed on disk", "the conflict banner");
    pump_for(&mut app, Duration::from_millis(1_500));
    app.press("label:Compare").expect("compare");
    app.wait_for("id:conflict-previous")
        .expect("the comparison panel");
    assert!(
        shows(app.screen(), "Target two"),
        "the comparison reads the new target: {:?}",
        app.screen().texts()
    );

    // Back to the untouched baseline without a pause between the two halves,
    // so they debounce into one batch and no missing state interrupts the
    // comparison. The read's stamp equals the tab's own version; the
    // comparison of B can no longer stay on screen as the disk's.
    std::fs::remove_file(&link).expect("unlink again");
    symlink_file(&target_one, &link).expect("retarget back");
    app.wait_for_gone("id:conflict-previous", Duration::from_secs(20))
        .expect("the comparison closes when the disk returns to the baseline");
}

#[test]
fn an_external_write_reloads_a_clean_tab_and_says_updated_from_disk() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.wait_for("text:# Original").expect("the document");

    let marks = SlipMarks::observe(&mut app);
    std::fs::write(&path, "# External\n").expect("external write");
    wait_for_text(&mut app, "Updated from disk", "the quiet notice");
    wait_for_text(&mut app, "# External", "the reloaded text");
    // The adopted text slips in: it arrives 6 points off its place and at
    // part ink, and settles to both (decision 6, lane 22-B). Only a
    // successful adoption sets the slip marker, so this is the clean
    // reload's own movement.
    let marks = marks.lock().unwrap();
    let offset = marks
        .node_set_to(SLIP_OFFSET_PX)
        .expect("the slip sets the text off its place");
    assert!(
        marks.starts_to(offset, 0.0),
        "the arriving text settles at its place"
    );
    let ink = marks
        .node_set_to(SLIP_DIM)
        .expect("the slip dims the arriving text");
    assert!(
        marks.starts_to(ink, 1.0),
        "the arriving text fades up to full ink"
    );
    assert_eq!(
        app.screen().count("id:conflict-banner").expect("selector"),
        0,
        "a clean reload raises no banner: {:?}",
        app.screen().texts()
    );
}

#[test]
fn an_external_write_to_a_dirty_tab_raises_the_conflict_banner() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.type_text(EDITOR, "\nLocal edit.")
        .expect("edit the buffer");

    let marks = SlipMarks::observe(&mut app);
    std::fs::write(&path, "# External\n").expect("external write");
    wait_for_text(&mut app, "Changed on disk", "the conflict banner");
    assert!(
        shows(app.screen(), "Local edit."),
        "the edits stay in the buffer: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "Updated from disk"),
        "a conflict shows no reload notice: {:?}",
        app.screen().texts()
    );
    // A conflict is not an adoption: the box never slips, even across the
    // debounce and the ticks that follow.
    pump_for(&mut app, Duration::from_millis(2_400));
    assert_eq!(
        marks.lock().unwrap().node_set_to(SLIP_OFFSET_PX),
        None,
        "a conflict plays no slip: {:?}",
        app.screen().texts()
    );
}

#[test]
fn the_apps_own_save_never_reloads_or_conflicts() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.type_text(EDITOR, "\nSaved edit.")
        .expect("edit the buffer");
    app.press_key("mod+s").expect("save");
    wait_for_text(&mut app, "Saved plan.md", "the save notice");
    assert!(
        std::fs::read_to_string(&path)
            .expect("read the saved file")
            .contains("Saved edit."),
        "the save reached the disk"
    );

    // The save's own events reach the watcher: give them more than the debounce
    // and two drain ticks (the drain runs on the app's 1 s ticker), and
    // nothing may reload or conflict.
    pump_for(&mut app, Duration::from_millis(2_400));
    assert_eq!(
        app.screen().count("id:conflict-banner").expect("selector"),
        0,
        "our own save is not an external change: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "Updated from disk"),
        "our own save shows no reload notice: {:?}",
        app.screen().texts()
    );
    assert!(
        shows(app.screen(), "Saved edit."),
        "the buffer keeps the saved text: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_delete_during_a_reloads_read_keeps_the_missing_banner() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    let release = fixture.config().join("release-reload-read");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.wait_for("text:# Original").expect("the document");

    // The external write starts a reload whose read parks on the gate.
    mt_app::test_vault::gate_read(&path, &release);
    let marks = SlipMarks::observe(&mut app);
    std::fs::write(&path, "# External\n").expect("external write");
    wait_for_marker(
        &mut app,
        "the reloaded read reaches its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&path) >= 1,
    );

    // The file is deleted while that read is still in flight: the banner goes
    // up, and the older read's answer must never clear it.
    std::fs::remove_file(&path).expect("delete the file");
    wait_for_text(&mut app, "Moved or deleted on disk", "the Save As banner");

    std::fs::write(&release, b"").expect("let the stale read finish");
    pump_for(&mut app, Duration::from_millis(800));
    assert!(
        shows(app.screen(), "Moved or deleted on disk"),
        "the delete notice survives the older read: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "Updated from disk"),
        "the stale read never reloads: {:?}",
        app.screen().texts()
    );
    assert!(
        shows(app.screen(), "# Original"),
        "the buffer is untouched: {:?}",
        app.screen().texts()
    );
    // A failed read is not an adoption either: no slip ever plays.
    assert_eq!(
        marks.lock().unwrap().node_set_to(SLIP_OFFSET_PX),
        None,
        "a failed read plays no slip: {:?}",
        app.screen().texts()
    );
}

#[test]
fn an_edit_during_a_reloads_read_keeps_the_edits_and_raises_the_banner() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    let release = fixture.config().join("release-reload-read");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.wait_for("text:# Original").expect("the document");

    mt_app::test_vault::gate_read(&path, &release);
    std::fs::write(&path, "# External\n").expect("external write");
    wait_for_marker(
        &mut app,
        "the reloaded read reaches its gate",
        Duration::from_secs(20),
        |_| mt_app::test_vault::gate_reads_started(&path) >= 1,
    );

    // The user edits while the disk is read.
    app.type_text(EDITOR, "\nLocal edit.")
        .expect("edit during the read");
    std::fs::write(&release, b"").expect("let the read finish");

    wait_for_text(&mut app, "Changed on disk", "the conflict banner");
    assert!(
        shows(app.screen(), "Local edit."),
        "the edits stay in the buffer: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "# External"),
        "the disk version is not adopted: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "Updated from disk"),
        "the refused reload shows no notice: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_document_opened_without_a_workspace_is_still_watched() {
    let fixture = support::AppFixture::new();
    let directory = tempfile::tempdir().expect("document dir");
    let path = directory.path().join("dropped.md");
    std::fs::write(&path, "# Dropped\n").expect("write dropped.md");

    let mut app = start(&fixture, None);
    app.drop_files("id:shell", vec![file_uri(&path)])
        .expect("drop the document");
    app.wait_for("text:# Dropped").expect("the document");

    // No workspace: the only watch is the dropped document's own directory.
    std::fs::write(&path, "# External drop\n").expect("external write");
    wait_for_text(&mut app, "# External drop", "the reloaded text");
    wait_for_text(&mut app, "Updated from disk", "the quiet notice");
}

#[test]
fn a_workspace_with_no_tabs_keeps_its_tree_current() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    std::fs::write(workspace.path().join("plan.md"), "# Plan\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    app.wait_for("id:workspace-home-file >> text:plan.md")
        .expect("the tree lists the file that was there");

    std::fs::write(workspace.path().join("appeared.md"), "# Appeared\n").expect("create a file");
    wait_for_marker(
        &mut app,
        "the tree lists the new file",
        Duration::from_secs(20),
        |screen| {
            screen
                .matches("id:workspace-home-file >> text:appeared.md")
                .unwrap_or(false)
        },
    );
}

#[test]
fn an_external_write_to_a_symlink_target_outside_the_workspace_reloads_the_clean_tab() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside dir");
    let Some(target) = linked_document(workspace.path(), outside.path()) else {
        return;
    };

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "link.md");
    app.wait_for("text:# Target one")
        .expect("the linked document is open");

    std::fs::write(&target, "# Target two\n").expect("external write to the target");
    wait_for_text(&mut app, "# Target two", "the reloaded text");
    wait_for_text(&mut app, "Updated from disk", "the quiet notice");
}

#[test]
fn an_external_write_to_a_symlink_target_raises_the_banner_on_a_dirty_tab() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let outside = tempfile::tempdir().expect("outside dir");
    let Some(target) = linked_document(workspace.path(), outside.path()) else {
        return;
    };

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "link.md");
    app.wait_for("text:# Target one")
        .expect("the linked document is open");
    app.type_text(EDITOR, "\nLocal edit.")
        .expect("edit the buffer");

    std::fs::write(&target, "# Target two\n").expect("external write to the target");
    wait_for_text(&mut app, "Changed on disk", "the conflict banner");
    assert!(
        shows(app.screen(), "Local edit."),
        "the edits stay in the buffer: {:?}",
        app.screen().texts()
    );
}

/// A link whose target lives inside the workspace: deleting the target must
/// raise the missing banner. The target's resolved spelling is the canonical
/// one (verbatim on Windows), the event's is the watch's, and only the one
/// normalized spelling matches them after the target is gone.
#[test]
fn deleting_a_symlink_target_inside_the_workspace_raises_the_missing_banner() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let link = workspace.path().join("link.md");
    let target = workspace.path().join("real.md");
    std::fs::write(&target, "# Real\n").expect("write the target");
    if let Err(error) = symlink_file(&target, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "link.md");
    app.wait_for("text:# Real")
        .expect("the linked document is open");

    std::fs::remove_file(&target).expect("delete the target");
    wait_for_text(&mut app, "Moved or deleted on disk", "the missing banner");
}

#[test]
fn a_retargeted_symlink_watch_follows_the_new_target() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let first = tempfile::tempdir().expect("first target dir");
    let second = tempfile::tempdir().expect("second target dir");
    let target_one = first.path().join("target.md");
    std::fs::write(&target_one, "# Target one\n").expect("write the first target");
    let target_two = second.path().join("target.md");
    std::fs::write(&target_two, "# Target two\n").expect("write the second target");
    let link = workspace.path().join("link.md");
    if let Err(error) = symlink_file(&target_one, &link) {
        eprintln!("skipping file-symlink test: {error}");
        return;
    }

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "link.md");
    app.wait_for("text:# Target one")
        .expect("the linked document is open");

    // The link is retargeted outside the app; the reload adopts the new
    // target, and the watch must follow it to its own directory.
    std::fs::remove_file(&link).expect("unlink");
    symlink_file(&target_two, &link).expect("retarget the link");
    wait_for_text(&mut app, "# Target two", "the adopted new target");

    std::fs::write(&target_two, "# Target two changed\n").expect("write the new target");
    wait_for_text(
        &mut app,
        "# Target two changed",
        "the new target's own event",
    );
}

#[test]
fn typing_right_after_a_save_does_not_raise_a_conflict() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.type_text(EDITOR, "\nSaved edit.")
        .expect("edit the buffer");
    app.press_key("mod+s").expect("save");
    wait_for_text(&mut app, "Saved plan.md", "the save notice");
    // The user keeps typing before the save's own event is drained.
    app.type_text(EDITOR, "\nTyped on.")
        .expect("keep typing after the save");

    pump_for(&mut app, Duration::from_millis(2_400));
    assert_eq!(
        app.screen().count("id:conflict-banner").expect("selector"),
        0,
        "the save's own event is not a conflict: {:?}",
        app.screen().texts()
    );
    assert!(
        shows(app.screen(), "Typed on."),
        "the newer typing stays in the buffer: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "Updated from disk"),
        "the save reloads nothing: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_manual_reload_answer_after_a_delete_keeps_the_missing_banner() {
    let fixture = support::AppFixture::new();
    let workspace = tempfile::tempdir().expect("workspace");
    let path = workspace.path().join("plan.md");
    let release = fixture.config().join("release-commit");
    std::fs::write(&path, "# Original\n").expect("write plan.md");

    let mut app = start_workspace(&fixture, workspace.path());
    open_from_home(&mut app, "plan.md");
    app.type_text(EDITOR, "\nLocal edit.")
        .expect("edit the buffer");
    std::fs::write(&path, "# External\n").expect("external write");
    wait_for_text(&mut app, "Changed on disk", "the conflict banner");

    // The manual reload's snapshot is read, then held before it commits.
    mt_app::test_vault::gate_commit(&path, &release);
    app.press("id:conflict-use-disk")
        .expect("ask for the disk version");
    app.wait_for("id:guard-reload").expect("the reload guard");
    app.press("id:guard-reload").expect("confirm the reload");
    wait_for_marker(
        &mut app,
        "the manual read to reach its commit",
        Duration::from_secs(20),
        |_| mt_app::test_vault::commit_gate_reached(&path),
    );

    // The file disappears while the read's answer waits to commit.
    std::fs::remove_file(&path).expect("delete the file");
    wait_for_text(&mut app, "Moved or deleted on disk", "the Save As banner");

    std::fs::write(&release, b"").expect("let the stale answer commit");
    pump_for(&mut app, Duration::from_millis(800));
    assert!(
        shows(app.screen(), "Moved or deleted on disk"),
        "the newer delete notice survives the older read: {:?}",
        app.screen().texts()
    );
    assert!(
        !shows(app.screen(), "Updated from disk"),
        "the stale read never reloads: {:?}",
        app.screen().texts()
    );
    assert!(
        shows(app.screen(), "Local edit."),
        "the buffer keeps the edit: {:?}",
        app.screen().texts()
    );
}
