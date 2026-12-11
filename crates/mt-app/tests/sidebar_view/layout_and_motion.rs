use super::*;

#[test]
fn the_sidebar_opens_a_file_from_the_tree_in_one_click() {
    let fixture = Fixture::new("workspace/first.md", "# First heading\n");
    fixture.write("workspace/second.md", "# Second heading\n");
    let mut app = fixture.start_in(WIDE);
    wait_for_title(&mut app, "first.md");
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);

    let second = "id:sidebar-tree >> role:button[second.md]";
    app.wait_for(second).expect("the second file in the tree");
    assert_row(&app, second, "sidebar-file");
    app.press(second).expect("one press opens second.md");
    wait_for_title(&mut app, "second.md");
    app.wait_for("id:source-editor >> text:# Second heading")
        .expect("the source editor shows the second document");
}

#[test]
fn ctrl_b_remembers_the_collapsed_sidebar() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    app.press_key("mod+b").expect("collapse the sidebar");
    wait_for_sidebar_width(&mut app, COLLAPSED);
    drop(app);

    let mut restarted = fixture.start_in(WIDE);
    wait_for_sidebar_width(&mut restarted, COLLAPSED);
}

/// The collapse and expand are Goal 22's Shoji motion, kept opaque (amendment
/// 6): the width travels over `RAIL_WIDEN_MS` with the rail's ease-out, and a
/// press that reverses it retargets from the frame on screen instead of
/// snapping to either end.
#[test]
fn collapsing_the_sidebar_retargets_from_the_frame_on_screen() {
    let fixture = Fixture::notes();
    let (mut app, trace) = traced_document(&fixture, false);
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    assert_eq!(sidebar_opacity(&app), 1.0, "the open panel is fully lit");

    dispatch_shortcut(&mut app, &trace, "mod+b");
    support::advance(&mut app, Duration::from_millis(48)).expect("advance into the collapse");
    let width = bounds(app.screen(), "sidebar").size.width.0;
    assert!(
        width > COLLAPSED && width < tokens::SIDEBAR_W,
        "the collapse is in flight at {width} points"
    );
    assert_eq!(
        sidebar_opacity(&app),
        1.0,
        "the Shoji surface stays opaque while it slides"
    );

    // Reverse mid-collapse: the width continues from where it is, without a
    // jump to either end.
    dispatch_shortcut(&mut app, &trace, "mod+b");
    let resumed = bounds(app.screen(), "sidebar").size.width.0;
    assert!(
        (resumed - width).abs() < 0.5,
        "the retarget starts on the collapse's frame: {width} -> {resumed}"
    );
    support::advance(&mut app, Duration::from_millis(400)).expect("finish the expansion");
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    assert_eq!(
        sidebar_opacity(&app),
        1.0,
        "the expanded panel ends fully lit"
    );
}

/// Reduced motion replaces the slide with light: the width lands in the
/// press's own frame while the panel crossfades out over the reduced
/// crossfade, then unmounts.
#[test]
fn reduced_motion_collapses_the_sidebar_by_opacity_only() {
    let fixture = Fixture::notes();
    let (mut app, trace) = traced_document(&fixture, true);
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    assert_eq!(sidebar_opacity(&app), 1.0, "the open panel is fully lit");

    dispatch_shortcut(&mut app, &trace, "mod+b");
    assert_eq!(
        bounds(app.screen(), "sidebar").size.width.0,
        COLLAPSED,
        "the width lands in the press's own frame"
    );
    assert_eq!(
        sidebar_opacity(&app),
        1.0,
        "the crossfade starts on this frame"
    );

    support::advance(&mut app, Duration::from_millis(48)).expect("advance into the crossfade");
    let opacity = sidebar_opacity(&app);
    assert!(
        opacity > 0.0 && opacity < 1.0,
        "the panel is fading through an intermediate light: {opacity}"
    );
    assert_eq!(
        bounds(app.screen(), "sidebar").size.width.0,
        COLLAPSED,
        "and nothing slides"
    );

    support::advance(&mut app, Duration::from_millis(120)).expect("finish the crossfade");
    assert!(
        node(app.screen(), "sidebar-panel").is_none(),
        "the faded panel unmounts"
    );
}

#[test]
fn the_narrow_layout_collapses_the_sidebar_and_overlays_it_without_pushing() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(NARROW);
    let started = app.clock().now();
    app.wait_until("the narrow stage starts at x=44", WAIT, |screen| {
        node(screen, "stage").is_some_and(|stage| stage.bounds.origin.x.0 == COLLAPSED)
    })
    .unwrap_or_else(|err| {
        panic!(
            "narrow layout after {:?} of manual frame time: sidebar width {}, stage x {}; {err}",
            app.clock().now().saturating_duration_since(started),
            bounds(app.screen(), "sidebar").size.width.0,
            bounds(app.screen(), "stage").origin.x.0,
        );
    });
    let assert_stage_stays = |screen: &Screen| {
        assert_eq!(bounds(screen, "stage").origin.x.0, COLLAPSED);
    };
    assert_stage_stays(app.screen());
    assert!(node(app.screen(), "sidebar-panel").is_none());

    let stage = node(app.screen(), "stage").expect("the narrow stage").id;
    let (positions, stage_xs) = mpsc::channel();
    app.observe(move |_, batch| {
        for item in &batch.items {
            if let MountItem::Frame { id, frame } = item
                && *id == stage
            {
                let _ = positions.send(frame.origin.x.0);
            }
        }
    });
    app.press_key("mod+b").expect("open the sidebar overlay");
    app.wait_until("the panel is fully open over the stage", WAIT, |screen| {
        assert_stage_stays(screen);
        node(screen, "sidebar-panel").is_some_and(|panel| {
            bounds(screen, "sidebar-panel-clip").size.width.0 == tokens::SIDEBAR_W
                && panel.bounds.intersects(&bounds(screen, "stage"))
        })
    })
    .expect("the open panel overlaps the stage without pushing it");

    app.press_key("escape")
        .expect("dismiss the sidebar overlay");
    app.wait_until("the overlay closes", WAIT, |screen| {
        assert_stage_stays(screen);
        node(screen, "sidebar-panel").is_none()
    })
    .expect("Escape removes the overlay without shifting the stage");
    for x in stage_xs.try_iter() {
        assert_eq!(x, COLLAPSED, "the overlay moved the stage during a frame");
    }
}

#[test]
fn the_view_button_cycles_in_order_and_the_shortcut_cycles_too() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    assert_view(&app, EDIT);
    for next in [SPLIT, PREVIEW, EDIT] {
        app.press("id:title-view").expect("press the view button");
        assert_view(&app, next);
    }
    app.press_key("mod+e").expect("cycle with Ctrl+E");
    assert_view(&app, SPLIT);
}

#[test]
fn cycling_moves_the_divider_to_the_matching_stop() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    wait_for_sidebar_width(&mut app, tokens::SIDEBAR_W);
    assert_stop(&app, 1.0);
    for ratio in [0.5, 0.0, 1.0] {
        step_view(&mut app);
        assert_stop(&app, ratio);
    }
}

#[test]
fn a_grab_at_the_divider_hit_edges_keeps_its_offset() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    step_view(&mut app);
    assert_stop(&app, 0.5);

    let path = touch_path(&app, "stage-divider");
    let center = bounds(app.screen(), "stage-divider").center();
    let edge = point(
        px(center.x.0 - (tokens::DIVIDER_HIT_W / 2.0 - 1.0)),
        center.y,
    );
    send_touch(&mut app, TouchPhase::Start, &path, edge);
    send_touch(
        &mut app,
        TouchPhase::Move,
        &path,
        point(px(edge.x.0 + 1.0), edge.y),
    );
    let expected = stage_width(&app) * 0.5 + 1.0;
    let actual = divider_x(&app);
    assert!(
        (actual - expected).abs() <= 1.5,
        "the edge grab moved with the pointer: divider at {actual:.2}, expected {expected:.2}"
    );
    send_touch(
        &mut app,
        TouchPhase::End,
        &path,
        point(px(edge.x.0 + 1.0), edge.y),
    );
    finish_camera(&mut app);
    assert_stop(&app, 0.5);
}

#[test]
fn dragging_the_divider_snaps_to_the_nearest_stop() {
    let fixture = Fixture::notes();
    let mut app = fixture.start_in(WIDE);
    step_view(&mut app);
    assert_stop(&app, 0.5);
    let width = stage_width(&app);

    app.drag_and_hold(
        DIVIDER,
        point(px(0.2 * width), px(0.0)),
        DragOptions::default(),
    )
    .expect("drag to 0.7 without releasing");
    assert_stop(&app, 0.7);
    app.drop_held().expect("release at 0.7");
    finish_camera(&mut app);
    assert_stop(&app, 0.5);

    app.drag(
        DIVIDER,
        point(px(-0.3 * width), px(0.0)),
        DragOptions::default(),
    )
    .expect("drag to 0.2 and release");
    finish_camera(&mut app);
    assert_stop(&app, 0.0);

    step_view(&mut app); // Preview -> Edit -> Split.
    step_view(&mut app);
    assert_stop(&app, 0.5);
    app.drag(
        DIVIDER,
        point(px(0.3 * width), px(0.0)),
        DragOptions::default(),
    )
    .expect("drag past 0.75 and release");
    finish_camera(&mut app);
    assert_stop(&app, 1.0);
}

#[test]
fn a_second_press_mid_slide_retargets_from_the_current_position() {
    let fixture = Fixture::notes();
    let (mut app, trace) = traced_document(&fixture, false);
    let width = stage_width(&app);
    let sample = Duration::from_millis(120);

    for (before, intermediate, target) in [(1.0, 0.5, 0.0), (0.5, 0.0, 1.0)] {
        if before == 0.5 {
            step_view(&mut app); // Preview -> Edit -> Split.
            step_view(&mut app);
        }
        assert_stop(&app, before);
        cycle_without_advancing(&mut app, &trace);
        support::advance(&mut app, sample).expect("advance part of the slide");
        let x1 = divider_x(&app);
        assert!(
            x1 > intermediate * width && x1 < before * width,
            "first slide is in flight: x={x1:.2}, from {} to {} points",
            before * width,
            intermediate * width
        );

        cycle_without_advancing(&mut app, &trace);
        let x2 = divider_x(&app);
        let remaining = target * width - x1;
        let jump = (x2 - x1) * remaining.signum();
        assert!(
            jump >= 0.0 && jump <= remaining.abs() * 0.1,
            "retarget toward {} points must not jump: {x1:.2} -> {x2:.2}",
            target * width
        );
        support::advance(&mut app, sample).expect("advance the retargeted slide");
        assert!(
            (divider_x(&app) - x2) * remaining.signum() > 0.0,
            "the retargeted slide moves toward its new stop"
        );
        finish_camera(&mut app);
        assert_stop(&app, target);
    }
}

#[test]
fn reduced_motion_fades_the_new_screen_without_sliding_it() {
    let fixture = Fixture::notes();
    let (mut app, trace) = traced_document(&fixture, true);
    assert_stop(&app, 1.0);
    let mut ids = stage_subtree(app.screen());
    trace.lock().expect("mount trace").animation.clear();

    cycle_without_advancing(&mut app, &trace);
    assert_stop(&app, 0.5);
    assert_eq!(
        bounds(app.screen(), "stage-source").size.width.0,
        stage_width(&app) * 0.5
    );
    ids.extend(stage_subtree(app.screen()));
    assert_dock_fade(&app, &trace, "Edit to Split");
    trace.lock().expect("mount trace").animation.clear();

    cycle_without_advancing(&mut app, &trace);
    assert_stop(&app, 0.0);
    assert_eq!(bounds(app.screen(), "stage-source").size.width.0, 0.0);
    assert_dock_fade(&app, &trace, "Split to Preview");
    ids.extend(stage_subtree(app.screen()));
    let trace = trace.lock().expect("mount trace");
    let transforms: Vec<_> = trace
        .bindings
        .iter()
        .filter(|(id, prop, _)| ids.contains(id) && matches!(prop, AnimationProp::Transform(_)))
        .collect();
    assert!(
        transforms.is_empty(),
        "the stage subtree has no animated transforms under reduced motion; got {transforms:?}"
    );
}

#[test]
fn reduced_motion_does_not_fade_a_context_dock_that_did_not_change() {
    let fixture = Fixture::notes();
    let (mut app, trace) = traced_document(&fixture, true);
    app.press("id:title-file").expect("open Context over Edit");
    app.wait_for("id:context-field")
        .expect("Context occupies the dock");
    trace.lock().expect("mount trace").animation.clear();
    cycle_without_advancing(&mut app, &trace);
    assert_view(&app, SPLIT);
    app.wait_for("id:context-field")
        .expect("the same surface still occupies the dock");
    let trace = trace.lock().expect("mount trace");
    let dock_opacity = dock_opacity_animation(&app, &trace);
    assert!(!trace.animation.iter().any(|item| matches!(item,
        MountItem::Animation(AnimationOp::Start { node, driver: Driver::Timing { to: 1.0, .. }, .. })
            if *node == dock_opacity)), "an unchanged Context dock must not fade");
}
