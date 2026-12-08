use super::*;

#[test]
fn switching_tabs_does_not_animate_the_conflict_banner() {
    use nsh_core::MountItem;

    let mut app = conflict_probe();
    // The probe's own banner entry settles first: a reflow still in
    // flight when the switch lands would read as the switch's.
    app.settle();
    let batches = capture_batches(&mut app);
    for expected_open in [false, true] {
        press_and_catch_up(&mut app, "id:probe-switch-tab");
        wait_for_banner_open(&mut app, expected_open);
        let height = node(&app, "conflict-banner-slot").bounds.size.height.0;
        assert_eq!(height > 0.0, expected_open, "banner must follow the tab");
        assert!(
            !batches.try_iter().flatten().any(|item| matches!(
                item,
                MountItem::LayoutAnimation(animation) if animation.update.is_some()
            )),
            "switching to a tab with conflict={expected_open} animated layout"
        );
        assert_eq!(
            app.screen()
                .layout_nodes()
                .iter()
                .any(|node| node.test_id.as_deref() == Some("conflict-banner")),
            expected_open,
            "switching must not leave the old banner mounted"
        );
    }
}

#[test]
fn switching_between_equal_conflict_banners_snaps_the_running_reflow() {
    use nsh_core::MountItem;

    let mut app = conflict_probe();
    app.settle();
    let ids = ["conflict-banner-slot", "tab-document-slot"];
    let final_bounds = ids.map(|id| node(&app, id).bounds);
    press_and_catch_up(&mut app, "id:probe-switch-tab");
    let batches = capture_batches(&mut app);
    press_and_catch_up(&mut app, "id:probe-conflict");
    let entering = ids.map(|id| node(&app, id).id);
    batches
        .try_iter()
        .find(|batch| {
            let frames = transitioned_frames(batch, motion::ENTER_MS);
            entering.iter().all(|id| frames.contains(id))
        })
        .expect("both equal-height target frames must have an entry tween");
    app.run_for(std::time::Duration::from_millis(32))
        .expect("advance partway through the entry tween");
    press_and_catch_up(&mut app, "id:probe-switch-tab");
    let switched = ids.map(|id| node(&app, id));
    // Headless reports target frames, not native tween samples.
    assert!(
        switched.each_ref().map(|node| node.bounds) == final_bounds
            && batches.try_iter().any(|batch| {
                entering.iter().all(|old| {
                    batch.iter().any(|item| {
                        matches!(
                            item, MountItem::Delete { id } if id == old
                        )
                    })
                }) && switched.iter().all(|node| {
                    batch.iter().any(|item| {
                        matches!(
                            item, MountItem::Frame { id, .. } if *id == node.id
                        )
                    })
                }) && !batch.iter().any(|item| {
                    matches!(
                        item, MountItem::LayoutAnimation(animation) if animation.update.is_some()
                    )
                })
            }),
        "the switch must replace the in-flight frames with final frames in one batch"
    );
}

#[test]
fn reduced_motion_during_banner_reflow_preserves_editor_undo() {
    let mut app = file_probe();
    app.type_text("label:Markdown source", "x")
        .expect("edit the file");
    let editor = node(&app, "source-editor").id;
    press_and_catch_up(&mut app, "id:probe-conflict");
    app.wait(Duration::from_millis(32)).expect("mid-reflow");
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("reduce motion");
    let same_editor = node(&app, "source-editor").id == editor;
    app.wait_for("id:source-editor >> text:/x/")
        .expect("the typed edit is still present");
    app.type_text("label:Markdown source", "")
        .expect("focus the editor");
    app.press_key("mod+z").expect("undo the edit");
    let undone = app
        .screen()
        .matches("id:source-editor >> text:/^Original buffer$/")
        .expect("read the source text");
    assert!(
        same_editor && undone,
        "editor retained: {same_editor}; undo worked: {undone}"
    );
}

#[test]
fn enabling_reduced_motion_snaps_a_running_banner_reflow() {
    use nsh_core::MountItem;

    let mut app = conflict_probe();
    app.settle();
    let ids = ["conflict-banner-slot", "tab-document-slot"];
    let final_bounds = ids.map(|id| node(&app, id).bounds);
    press_and_catch_up(&mut app, "id:probe-switch-tab");
    let batches = capture_batches(&mut app);
    press_and_catch_up(&mut app, "id:probe-conflict");
    let moving = ids.map(|id| node(&app, id).id);
    batches
        .try_iter()
        .find(|batch| {
            let frames = transitioned_frames(batch, motion::ENTER_MS);
            moving.iter().all(|id| frames.contains(id))
        })
        .expect("banner and document must have an entry tween");
    app.wait(std::time::Duration::from_millis(32))
        .expect("advance partway through reflow");
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("reduce motion");
    app.settle();
    let snapped = ids.map(|id| node(&app, id));
    assert!(
        snapped.each_ref().map(|node| node.id) == moving
            && snapped.each_ref().map(|node| node.bounds) == final_bounds
            && batches.try_iter().any(|batch| {
                snapped.iter().all(|node| {
                    batch.iter().any(|item| {
                        matches!(
                            item, MountItem::Frame { id, .. } if *id == node.id
                        )
                    })
                }) && !batch.iter().any(|item| {
                    matches!(
                        item, MountItem::LayoutAnimation(animation) if animation.update.is_some()
                    )
                })
            }),
        "reduced motion must resend the final frames without replacing their nodes"
    );
}

#[test]
fn using_disk_version_keeps_compare_content_mounted_during_banner_exit() {
    fn content(node: &LayoutNode) -> Option<&str> {
        node.text.as_ref().map(|text| text.text.text.as_str())
    }

    let mut app = conflict_probe();
    // The banner's entry settles before its controls are pressed: a
    // remount still queued would leave the press on a stale node.
    app.settle();
    press_and_catch_up(&mut app, "id:conflict-compare");
    app.wait_for_within("id:conflict-previous", std::time::Duration::from_secs(20))
        .expect("comparison");
    let before = app.screen().layout_nodes();
    let watched: Vec<_> = before
        .iter()
        .filter(|node| {
            node.test_id.as_deref() == Some("conflict-previous")
                || matches!(
                    content(node),
                    Some("Difference 1 of 1" | "Updated disk contents")
                )
        })
        .collect();
    assert_eq!(watched.len(), 3, "Compare controls, counter and disk text");
    press_and_catch_up(&mut app, "id:conflict-use-disk");
    app.wait_for_within("id:guard-reload", std::time::Duration::from_secs(20))
        .expect("the reload guard");
    // Answer without Headless's settle step, which would finish the fade.
    press_and_catch_up(&mut app, "id:guard-reload");
    // The answer comes from the reload's read thread: wait for its batch
    // without moving the manual clock, so the exit fade stays where the
    // answer left it.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !app
        .screen()
        .matches("id:source-editor >> text:Updated disk contents")
        .unwrap()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "the disk version never landed: {:?}",
            app.screen().texts()
        );
        let _ = app.next_batch(std::time::Duration::from_millis(25));
    }
    // Headless clips against the final zero-height frame, not the native
    // interpolated frame. Check the mounted nodes rather than visibility.
    let after = app.screen().layout_nodes();
    for expected in watched {
        assert!(
            after
                .iter()
                .any(|node| node.id == expected.id && content(node) == content(expected)),
            "Compare content was removed or changed during the fade: {expected:?}"
        );
    }
    app.wait(Duration::from_millis(motion::EXIT_MS as u64 / 2))
        .expect("reach the middle of the conflict exit");
    let comparison = node(&app, "conflict-previous").id;
    let tab_count = |app: &Headless| {
        app.screen()
            .layout_nodes()
            .iter()
            .filter(|node| node.test_id.as_deref() == Some("sidebar-outside-row"))
            .count()
    };
    assert_eq!(tab_count(&app), 2);
    press_and_catch_up(&mut app, "id:probe-close-other-tab");
    assert_eq!(tab_count(&app), 1);
    assert_eq!(node(&app, "conflict-previous").id, comparison);
    app.run_for(Duration::from_millis(motion::EXIT_MS as u64 / 2))
        .expect("finish the conflict exit on its original schedule");
    assert!(
        !app.screen()
            .layout_nodes()
            .iter()
            .any(|node| node.id == comparison),
        "closing an inactive tab stranded the fading comparison"
    );
}

#[test]
fn revealing_a_banner_grows_its_existing_slot_and_reflows_the_document() {
    let mut app = recovery_probe();
    let before = node(&app, "recovery-banner-slot");
    let document = node(&app, "document-slot");
    let batches = capture_batches(&mut app);
    press(&mut app, "probe-show-recovery");
    let after = node(&app, "recovery-banner-slot");
    let transitioned: Vec<_> = batches
        .try_iter()
        .map(|batch| transitioned_frames(&batch, motion::ENTER_MS))
        .collect();
    assert!(
        before.id == after.id
            && before.bounds.size.height.0 == 0.0
            && after.bounds.size.height.0 > 0.0
            && node(&app, "document-slot").bounds.origin.y.0 > document.bounds.origin.y.0
            && transitioned
                .iter()
                .any(|frames| frames.contains(&before.id) && frames.contains(&document.id)),
        "the existing banner slot must expand from zero and move the document in the same transition: {transitioned:?}"
    );
}

#[test]
fn restoring_the_last_draft_keeps_the_banner_mounted_during_its_exit() {
    use nsh_core::{
        MountItem, ViewStyle,
        animation::{AnimationOp, Driver},
        transition::Live,
    };

    let mut app = recovery_probe();
    let no_banner_top = node(&app, "document-slot").bounds.origin.y.0;
    let batches = capture_batches(&mut app);
    press_and_catch_up(&mut app, "id:probe-show-recovery");
    app.run_for(Duration::from_millis(motion::ENTER_MS as u64))
        .expect("finish the banner entry");
    let open_slot = node(&app, "recovery-banner-slot");
    let slot = open_slot.id;
    let open_document = node(&app, "document-slot");
    let banner = node(&app, "recovery-banner").id;
    let opacity = binding_nodes(
        &batches.try_iter().flatten().collect::<Vec<_>>(),
        node(&app, "banner-fade").id,
    )[0];
    press_and_catch_up(&mut app, "id:recovery-restore-0");
    assert!(app.screen().shows("Recovered text"));

    app.wait(Duration::from_millis(motion::EXIT_MS as u64 / 2))
        .expect("reach the middle of the banner exit");
    assert_eq!(node(&app, "recovery-banner").id, banner);
    let exit: Vec<_> = batches.try_iter().collect();
    let sample = |before: &LayoutNode, after: &LayoutNode| {
        let mut frame = after.bounds;
        if before.id == after.id
            && exit
                .iter()
                .any(|batch| transitioned_frames(batch, motion::EXIT_MS).contains(&after.id))
        {
            let mut live = Live::default();
            let mut style = Box::<ViewStyle>::default();
            frame = before.bounds;
            live.move_frame(
                frame,
                after.bounds,
                motion::ease_out_layout(motion::EXIT_MS),
            );
            live.step(0.0, &mut frame, &mut style);
            live.step(f64::from(motion::EXIT_MS) / 2000.0, &mut frame, &mut style);
        }
        frame
    };
    let mid_slot = sample(&open_slot, &node(&app, "recovery-banner-slot"));
    let document = node(&app, "document-slot");
    let mid_document = sample(&open_document, &document);
    assert!(
        mid_slot.size.height.0 > 0.0 && mid_slot.size.height.0 < open_slot.bounds.size.height.0
    );
    let mid_bottom = mid_slot.origin.y.0 + mid_slot.size.height.0;
    assert!(
        (mid_document.origin.y.0 - mid_bottom).abs() < 0.01,
        "the document top {} must follow the collapsing banner bottom {mid_bottom}",
        mid_document.origin.y.0
    );
    let editor = node(&app, "source-editor");
    let mut first_editor = editor.clone();
    first_editor.bounds.size.height = exit
        .iter()
        .flatten()
        .find_map(|item| match item {
            MountItem::Frame { id, frame } if *id == editor.id => Some(frame.size.height),
            _ => None,
        })
        .expect("the new editor's first native frame");
    let mid_editor = sample(&first_editor, &editor);
    let editor_bottom = mid_document.origin.y.0
        + (mid_editor.origin.y.0 - document.bounds.origin.y.0)
        + mid_editor.size.height.0;
    let document_bottom = mid_document.origin.y.0 + mid_document.size.height.0;
    assert!(
        (editor_bottom - document_bottom).abs() < 0.01,
        "the editor bottom {editor_bottom} must fill the current slot ending at {document_bottom}"
    );
    assert!(document.clips, "the document slot must clip its children");
    assert!(editor.bounds.origin.x.0 >= document.bounds.origin.x.0);
    assert!(exit.iter().any(|batch| {
        transitioned_frames(batch, motion::EXIT_MS).contains(&slot)
            && batch.iter().any(|item| {
                matches!(
                    item,
                    MountItem::Frame { id, frame } if *id == slot && frame.size.height.0 == 0.0
                )
            })
    }));
    assert!(exit.iter().flatten().any(|item| matches!(
        item,
        MountItem::Animation(AnimationOp::Start {
            node,
            driver: Driver::Timing { to: 0.0, duration_ms, .. },
            ..
        }) if *node == opacity && *duration_ms == motion::EXIT_MS
    )));
    app.run_for(Duration::from_millis(motion::EXIT_MS as u64 / 2))
        .expect("finish the banner exit");
    assert_eq!(node(&app, "document-slot").bounds.origin.y.0, no_banner_top);
    assert!(
        !app.screen()
            .layout_nodes()
            .iter()
            .any(|node| node.test_id.as_deref() == Some("recovery-banner"))
    );
}

#[test]
fn dismissing_a_banner_animates_the_content_reflow_with_its_fade() {
    use nsh_core::{MountItem, animation::AnimationOp};

    let mut app = recovery_probe();
    let batches = capture_batches(&mut app);
    press(&mut app, "probe-show-recovery");
    let slot = node(&app, "recovery-banner-slot");
    let document = node(&app, "document-slot");
    let all: Vec<_> = batches.try_iter().flatten().collect();
    let fade = node(&app, "banner-fade");
    let opacity = binding_nodes(&all, fade.id)[0];
    press(&mut app, "recovery-discard-0");
    app.wait_for_gone("id:recovery-banner", std::time::Duration::from_secs(2))
        .unwrap();
    let exit: Vec<_> = batches.try_iter().collect();
    let transitioned: Vec<_> = exit
        .iter()
        .map(|batch| transitioned_frames(batch, motion::EXIT_MS))
        .collect();
    let mut animator = nsh_core::animation::Animator::default();
    animator.apply(&MountItem::Animation(AnimationOp::CreateValue {
        node: opacity,
        value: 1.0,
    }));
    animator.tick(1.0);
    for item in exit.iter().flatten() {
        if matches!(item, MountItem::Animation(AnimationOp::Start { node, .. }) if *node == opacity)
        {
            animator.apply(item);
        }
    }
    animator.tick(1.0);
    animator.tick(1.05);
    let mid_fade = animator.value(opacity);
    animator.tick(1.2);
    assert!(
        transitioned
            .iter()
            .any(|frames| frames.contains(&slot.id) && frames.contains(&document.id))
            && node(&app, "recovery-banner-slot").bounds.size.height.0 == 0.0
            && mid_fade > 0.0
            && mid_fade < 1.0
            && animator.value(opacity) == 0.0,
        "the slot and document must reflow during the banner's fade: {transitioned:?}, opacity {mid_fade}"
    );
}
