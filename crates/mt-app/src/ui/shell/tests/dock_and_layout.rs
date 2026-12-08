use super::*;

#[component]
fn DockedFieldProbe() -> impl IntoElement {
    let state = AppState::new();
    if let Some(parent) = probe_path().parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(probe_path());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(control("probe-review", &state, |state| {
            state
                .review_unavailable
                .set(Some(ReviewUnavailable::NotSetUp));
        }))
        .child(control("probe-context", &state, |state| {
            state.context_open.set(true);
        }))
        .child(control("probe-revision", &state, |state| {
            present_revision_over_probe(state);
        }))
        .child(shell(state, Language::English, Layout::Medium))
}

// The controls sit on one row: a column of them costs the shell height
// the dock's footers need at 1040 points.
#[component]
fn DockAuditProbe() -> impl IntoElement {
    let state = AppState::new();
    if let Some(parent) = probe_path().parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(probe_path());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            view()
                .flex_row()
                .child(control("probe-revision", &state, |state| {
                    present_revision_over_probe(state);
                }))
                .child(control("probe-recovery", &state, move |state| {
                    state
                        .recovery_records
                        .set(vec![recovered_record(), second_recovered_record()]);
                }))
                .child(control("probe-close-dirty", &state, |state| {
                    if let Some(tab) = state.active_tab() {
                        tab.dirty.set(true);
                        state.request_close_tab(tab.id);
                    }
                })),
        )
        .child(shell(state, Language::English, Layout::Medium))
}

#[test]
fn the_medium_window_with_the_sidebar_open_keeps_field_actions_whole() {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<DockedFieldProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(1040.0), Points(720.0)))
        .expect("the 1040 point window");
    app.wait_for("text:Describe the next release.")
        .expect("the probe document");
    assert_eq!(
        node(&app, "sidebar").bounds.size.width.0,
        tokens::SIDEBAR_W,
        "the repro needs the sidebar expanded"
    );

    press(&mut app, "probe-review");
    app.wait_for("id:review-unavailable")
        .expect("the review field");
    for action in ["review-open-settings", "review-again", "review-close"] {
        assert_action_whole(&app, action);
    }
    press(&mut app, "review-close");
    app.wait_for_gone("id:review-unavailable", std::time::Duration::from_secs(2))
        .expect("the whole Close action closes the field");

    press(&mut app, "probe-context");
    app.wait_for("id:context-field").expect("the context field");
    for action in ["context-review", "context-refresh", "context-close"] {
        assert_action_whole(&app, action);
    }
    press(&mut app, "context-close");
    app.wait_for_gone("id:context-field", std::time::Duration::from_secs(2))
        .expect("the whole Close action closes the field");

    press(&mut app, "probe-revision");
    app.wait_for("id:revision-field")
        .expect("the revision field");
    for action in ["revision-accept", "revision-reject"] {
        assert_action_whole(&app, action);
    }
}

#[component]
fn ConflictContextProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().expect("conflict fixture directory"));
    let path = directory.path().join("conflict.md");
    std::fs::write(&path, "Original buffer").expect("write fixture");
    state.open_file(path.clone());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(control("probe-conflict", &state, move |state| {
            let _keep_directory = &directory;
            std::fs::write(&path, "Updated disk contents").expect("external write");
            if let Some(tab) = state.active_tab() {
                tab.conflict.set(true);
            }
        }))
        .child(control("probe-context", &state, |state| {
            state.context_open.set(true);
        }))
        .child(shell(state, Language::English, Layout::Medium))
}

#[test]
fn the_conflict_banner_with_context_open_keeps_every_action_whole() {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<ConflictContextProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(1040.0), Points(720.0)))
        .expect("the 1040 point window");
    app.wait_for("text:Original buffer")
        .expect("the conflict fixture loaded");
    press_and_catch_up(&mut app, "id:probe-conflict");
    app.wait_for("id:conflict-banner").expect("conflict banner");
    app.settle();
    assert_eq!(
        node(&app, "sidebar").bounds.size.width.0,
        tokens::SIDEBAR_W,
        "the repro needs the sidebar expanded"
    );

    press(&mut app, "probe-context");
    app.wait_for("id:context-field").expect("the context field");
    for action in [
        "conflict-compare",
        "conflict-keep-mine",
        "conflict-use-disk",
        "conflict-save-as",
    ] {
        assert_action_whole_in(&app, "conflict-banner", action);
    }
    press(&mut app, "conflict-compare");
    app.wait_for("id:conflict-previous")
        .expect("the whole Compare action opened the comparison");
}

#[component]
fn ReviewWaitingFooterProbe() -> impl IntoElement {
    use crate::state::{ReviewSection, ReviewView};

    let state = AppState::new();
    state.new_document();
    let owner = state.active.get().expect("the revision's tab");
    state.new_document();
    let shown = state.active.get().expect("the result's tab");
    state.arm_request_for_test(crate::state::RequestKind::Revision, owner);
    state.review_view.set(Some(ReviewView {
        sections: vec![ReviewSection {
            title: "Stated goal".to_owned(),
            items: vec!["one".to_owned()],
        }],
        tab_id: Some(shown),
        ..ReviewView::default()
    }));
    state.review_open.set(true);
    view()
        .w_full()
        .h(relative(1.0))
        .child(shell(state, Language::English, Layout::Medium))
}

#[test]
fn the_review_footer_keeps_close_whole_while_a_revision_runs_elsewhere() {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<ReviewWaitingFooterProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the probe");
    app.set_viewport(nsh_core::Size::new(Points(1260.0), Points(720.0)))
        .expect("the 1260 point window");
    app.wait_for("id:review-footer").expect("the review footer");
    app.wait_for("text:Waiting for Revision on another document.")
        .expect("the waiting line widens the footer");
    assert_eq!(
        node(&app, "sidebar").bounds.size.width.0,
        tokens::SIDEBAR_W,
        "the repro needs the sidebar expanded"
    );

    assert_action_whole(&app, "review-close");
    press(&mut app, "review-close");
    app.wait_for_gone("id:review-field", std::time::Duration::from_secs(2))
        .expect("the whole Close action closes the review");
}

#[test]
fn the_dock_and_banners_keep_their_action_rows_whole_at_both_medium_widths() {
    for width in [1040.0, 1260.0] {
        let mut config = EngineConfig::new(
            nsh_testing::windowed_root::<DockAuditProbe>().tokens(tokens::theme()),
        );
        config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
        let mut app = Headless::start(config).expect("start the probe");
        app.set_viewport(nsh_core::Size::new(Points(width), Points(720.0)))
            .expect("a medium window");
        app.wait_for("text:Describe the next release.")
            .expect("the probe document");
        assert_eq!(
            node(&app, "sidebar").bounds.size.width.0,
            tokens::SIDEBAR_W,
            "the repro needs the sidebar expanded at {width}"
        );

        press(&mut app, "probe-revision");
        app.wait_for("id:revision-field")
            .expect("the revision field");
        for action in ["revision-done", "revision-copy", "revision-close"] {
            assert_action_whole(&app, action);
        }

        press(&mut app, "probe-recovery");
        app.wait_for("id:recovery-banner")
            .expect("the recovery banner");
        for action in [
            "recovery-restore-all",
            "recovery-discard-all",
            "recovery-restore-0",
            "recovery-discard-0",
            "recovery-restore-1",
            "recovery-discard-1",
        ] {
            assert_action_whole_in(&app, "recovery-banner", action);
        }

        press(&mut app, "probe-close-dirty");
        app.wait_for("id:guard-card").expect("the guard card");
        for action in ["guard-save", "guard-dont-save", "guard-cancel"] {
            assert_action_whole_in(&app, "guard-card", action);
        }

        assert_text_whole_in(&app, "field", "Undo");
    }
}

fn text_x(app: &Headless, text: &str) -> f32 {
    app.screen()
        .layout_nodes()
        .iter()
        .filter_map(|node| node.text.as_ref())
        .filter(|laid| laid.text.text.as_str() == text)
        .map(|laid| laid.content.origin.x.0)
        .reduce(f32::min)
        .unwrap_or_else(|| panic!("no `{text}` on screen: {:?}", app.screen().texts()))
}

/// The field's surfaces start one field gap right of the column, once,
/// for the review and the preview alike.
#[test]
fn every_field_surface_starts_one_field_gap_from_the_column() {
    let mut app = start(nsh_testing::windowed_root::<WideProbe>(), 1440.0);
    press(&mut app, "probe-review-open");
    app.wait_for("id:review-lens").expect("the review's lens");
    let review_column = node(&app, "stage-source").bounds;
    let lens = node(&app, "review-lens").bounds.origin.x.0;

    press(&mut app, "probe-review-close");
    press(&mut app, "probe-split");
    app.wait_for("id:preview-field").expect("the preview field");
    app.wait_until(
        "the divider reaches Split",
        Duration::from_secs(5),
        |screen| {
            let nodes = screen.layout_nodes();
            let width = |id| {
                nodes
                    .iter()
                    .find(|node| node.test_id.as_deref() == Some(id))
                    .map_or(0.0, |node| node.bounds.size.width.0)
            };
            width("stage-source") > 0.0 && width("stage-source") == width("stage-dock")
        },
    )
    .expect("the divider reaches the middle");
    let split_column = node(&app, "stage-source").bounds;
    let label = text_x(&app, "Preview");

    let field_x =
        |column: Bounds<Points>| column.origin.x.0 + column.size.width.0 + tokens::FIELD_GAP;
    assert_eq!(
        lens,
        field_x(review_column),
        "the review's lens starts at x{lens}"
    );
    assert_eq!(
        label,
        field_x(split_column),
        "the preview's label starts at x{label}"
    );
}

/// Below 1040 the field overlays the right 46% of the window, and its
/// surface still starts one field gap in.
#[test]
fn the_overlay_field_keeps_the_field_gap() {
    let width = 1000.0;
    let mut app = start(nsh_testing::windowed_root::<NarrowProbe>(), width);
    press(&mut app, "probe-review-open");
    app.wait_for("id:review-lens").expect("the review's lens");
    let lens = node(&app, "review-lens").bounds.origin.x.0;
    let expected = width * (1.0 - Layout::OVERLAY_FRACTION) + tokens::FIELD_GAP;
    assert!(
        (lens - expected).abs() < 0.5,
        "the overlay's lens starts at x{lens}, not x{expected}"
    );
}

#[test]
fn a_live_undo_stays_inside_the_visible_editor_column() {
    let mut app = start(Root::of::<NarrowProbe>(), 1000.0);
    press(&mut app, "probe-split");
    app.wait_for("id:preview-field").expect("the preview");
    assert_undo_inside_visible_column(&mut app, 1000.0);

    let mut app = start(Root::of::<WideProbe>(), 1280.0);
    press(&mut app, "probe-split");
    app.wait_for("id:preview-field").expect("the preview");
    assert_undo_inside_visible_column(&mut app, 1280.0);

    let mut app = start(Root::of::<NarrowProbe>(), 1000.0);
    assert_undo_inside_visible_column(&mut app, 1000.0);
}

fn assert_undo_inside_visible_column(app: &mut Headless, width: f32) {
    press(app, "probe-discard-recovered");
    app.wait_for("id:status-undo").expect("the live Undo");
    let column = node(app, "column").bounds;
    let undo = node(app, "status-undo").bounds;
    let visible_right = if Layout::of(width).field_overlays() {
        width * (1.0 - Layout::OVERLAY_FRACTION)
    } else {
        column.origin.x.0 + column.size.width.0
    };

    app.press("id:status-undo")
        .unwrap_or_else(|why| panic!("press the live Undo: {why}"));
    app.wait_for("id:recovery-row-0")
        .expect("the discarded draft returns");

    let left = undo.origin.x.0;
    let right = left + undo.size.width.0;
    assert!(
        left >= column.origin.x.0,
        "the Undo starts at x{left}, left of the column at x{}",
        column.origin.x.0
    );
    assert!(
        right <= visible_right + 0.5,
        "the Undo ends at x{right}, outside the visible column at x{visible_right}"
    );
}

#[test]
fn a_live_undo_stays_clear_of_the_preview_at_220_points() {
    let width = 220.0;
    let mut app = start(Root::of::<NarrowProbe>(), width);
    press(&mut app, "probe-split");
    app.wait_for("id:preview-field").expect("the preview");
    press(&mut app, "probe-discard-recovered");
    app.wait_for("id:status-undo").expect("the live Undo");
    assert_undo_left_of_overlay_and_pressable(&mut app, width);
}

#[test]
fn a_live_undo_follows_a_resize_inside_one_split_instance() {
    let mut app = start(Root::of::<NarrowProbe>(), 1000.0);
    press(&mut app, "probe-split");
    app.wait_for("id:preview-field").expect("the preview");
    press(&mut app, "probe-discard-recovered");
    app.wait_for("id:status-undo").expect("the live Undo");

    app.set_viewport(nsh_core::Size::new(Points(900.0), Points(900.0)))
        .expect("shrink the window to 900 pt");
    assert_undo_left_of_overlay_and_pressable(&mut app, 900.0);
}

fn assert_undo_left_of_overlay_and_pressable(app: &mut Headless, width: f32) {
    let column = node(app, "column").bounds;
    let undo = node(app, "status-undo").bounds;
    let overlay_left = Layout::of(width).field_left(width);
    let left = undo.origin.x.0;
    let right = left + undo.size.width.0;
    assert!(
        left >= column.origin.x.0,
        "the Undo starts at x{left}, left of the column at x{}",
        column.origin.x.0
    );
    assert!(
        right <= overlay_left + 0.5,
        "the Undo is x{left}..{right}, past the overlay's edge at x{overlay_left}"
    );

    app.press("id:status-undo")
        .unwrap_or_else(|why| panic!("press the live Undo: {why}"));
    app.wait_for("id:recovery-row-0")
        .expect("the discarded draft returns");
}

/// Opening a review leaves your text where it was: the line numbers it
/// shows sit in the column's left gap, at one size, the active line's
/// included.
#[test]
fn opening_a_review_does_not_move_the_text() {
    let mut app = start(nsh_testing::windowed_root::<WideProbe>(), 1440.0);
    let first = "# Release plan";
    let before = text_x(&app, first);
    let column = node(&app, "column").bounds;
    let measure_x = column.origin.x.0 + tokens::COLUMN_GAP;
    assert!(
        before >= measure_x && before < measure_x + tokens::SPACE_2,
        "the first glyph at x{before}, not at the measure (x{measure_x})"
    );

    press(&mut app, "probe-review-open");
    app.wait_for("id:review-lens").expect("the review's lens");
    let after = text_x(&app, first);
    assert_eq!(after, before, "opening the review moved the text");

    // The numbers live in the gap between the rail and the measure.
    let numbers: Vec<LayoutNode> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| {
            node.text
                .as_ref()
                .is_some_and(|laid| matches!(laid.text.text.as_str(), "1" | "2" | "3"))
        })
        .collect();
    assert_eq!(numbers.len(), 3, "lines 1-3 numbered once each");
    for number in &numbers {
        let left = number.bounds.origin.x.0;
        let right = left + number.bounds.size.width.0;
        assert!(
            left >= column.origin.x.0 && right <= before,
            "a line number spans x{left}..{right}, outside the gap x{}..{before}",
            column.origin.x.0
        );
    }

    // The active line's number (the caret is on line 1) is set like
    // every other: 11px, in the same ink.
    let active = app
        .screen()
        .span_style("id:source-editor >> text:/^1$/")
        .expect("line 1's number");
    let other = app
        .screen()
        .span_style("id:source-editor >> text:/^2$/")
        .expect("line 2's number");
    assert_eq!(active.font_size.0, 11.0, "the active line's number size");
    assert_eq!(other.font_size.0, 11.0, "another line's number size");
    assert_eq!(active.color, other.color, "the active line's number ink");

    press(&mut app, "probe-review-close");
    assert_eq!(
        text_x(&app, first),
        before,
        "closing the review moved the text"
    );
}

/// The welcome is not an input, so it draws no caret.
#[test]
fn the_welcome_draws_no_caret() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<WelcomeProbe>().tokens(tokens::theme()),
    ))
    .expect("start the probe");
    app.wait_for("id:welcome").expect("the welcome");
    assert!(
        !app.screen().matches("id:welcome-caret").expect("selector"),
        "the welcome draws a caret"
    );
}
