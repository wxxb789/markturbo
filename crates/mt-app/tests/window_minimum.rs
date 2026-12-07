//! The window's declared minimum: at it the title row's controls stay inside
//! the client area and the editor column's Undo stays pressable in Split.

use std::time::Duration;

use nsh_engine::Points;
use nsh_testing::Headless;

mod support;

fn bounds(app: &Headless, id: &str) -> nsh_core::geometry::Bounds<Points> {
    app.screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(id))
        .unwrap_or_else(|| panic!("`{id}` on screen"))
        .bounds
}

#[test]
fn the_minimum_window_keeps_the_title_row_and_the_editor_undo_usable() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:shell").expect("the shell");

    // A document with a live Undo on the editor's own status line.
    app.press_key("mod+n").expect("a new document");
    app.wait_for("label:Markdown source").expect("the editor");
    app.press("id:title-settings").expect("open the title menu");
    app.wait_for("id:title-menu").expect("the menu");
    app.press("id:title-menu-settings").expect("open Settings");
    app.wait_for("id:settings-page").expect("the settings page");
    app.press("id:usage-clear").expect("clear the counts");
    app.wait_for("id:status-action").expect("the Undo");
    app.press("id:settings-close").expect("close Settings");
    app.wait_for("id:status-action")
        .expect("the Undo follows the editor surface");

    // Split: the editor column holds the Undo at its foot.
    for _ in 0..3 {
        if app
            .screen()
            .matches("id:title-view >> text:Split")
            .expect("a valid selector")
        {
            break;
        }
        app.press("id:title-view").expect("cycle the view");
        app.settle();
    }
    assert!(
        app.screen()
            .matches("id:title-view >> text:Split")
            .expect("a valid selector"),
        "the view is Split: {:?}",
        app.screen().texts()
    );

    let minimum = nsh_core::Size::new(
        Points(mt_app::ui::tokens::WINDOW_MIN_W),
        Points(mt_app::ui::tokens::WINDOW_MIN_H),
    );
    app.set_viewport(minimum).expect("the minimum viewport");
    app.settle();

    // Every title-row control is inside the row and the window, side by side.
    let row = bounds(&app, "title-row");
    assert_eq!(
        row.size.width.0,
        mt_app::ui::tokens::WINDOW_MIN_W,
        "the shell fills the minimum width"
    );
    let controls: Vec<(String, nsh_core::geometry::Bounds<Points>)> = [
        "title-view",
        "title-review",
        "title-settings",
        "title-menu-anchor",
    ]
    .into_iter()
    .map(|id| (id.to_owned(), bounds(&app, id)))
    .collect();
    for (id, at) in &controls {
        assert!(
            at.origin.x.0 >= -0.5
                && at.origin.y.0 >= -0.5
                && at.origin.x.0 + at.size.width.0 <= mt_app::ui::tokens::WINDOW_MIN_W + 0.5
                && at.origin.y.0 + at.size.height.0 <= row.size.height.0 + 0.5,
            "{id} is outside the title row at the minimum: {at:?}"
        );
    }
    let mut leaves: Vec<(String, nsh_core::geometry::Bounds<Points>)> =
        ["title-view", "title-review", "title-menu-anchor"]
            .into_iter()
            .map(|id| (id.to_owned(), bounds(&app, id)))
            .collect();
    leaves.sort_by(|a, b| a.1.origin.x.0.total_cmp(&b.1.origin.x.0));
    for pair in leaves.windows(2) {
        let (left, right) = (&pair[0], &pair[1]);
        assert!(
            left.1.origin.x.0 + left.1.size.width.0 <= right.1.origin.x.0 + 0.5,
            "{} overlaps {} at the minimum: {:?} / {:?}",
            left.0,
            right.0,
            left.1,
            right.1
        );
    }

    // The Undo is on screen, reachable, and restores.
    let undo = bounds(&app, "status-action");
    assert!(
        undo.origin.x.0 >= -0.5
            && undo.origin.y.0 >= -0.5
            && undo.origin.x.0 + undo.size.width.0 <= mt_app::ui::tokens::WINDOW_MIN_W + 0.5
            && undo.origin.y.0 + undo.size.height.0 <= mt_app::ui::tokens::WINDOW_MIN_H + 0.5,
        "the Undo is outside the minimum window: {undo:?}"
    );
    let undo_control = app.screen().id("id:status-undo").expect("the Undo control");
    assert_eq!(
        app.screen()
            .press_target("id:status-action")
            .expect("a valid selector"),
        Some(undo_control),
        "the Undo's own control hears the press at the minimum"
    );
    app.press("id:status-action").expect("undo the clear");
    app.wait_for_gone("id:status-action", Duration::from_secs(5))
        .expect("the Undo is spent");
}

/// Goal 21 lane 21-B: a modal card keeps a margin at the minimum window, so
/// the scrim still frames it and nothing touches the window edge.
#[test]
fn the_close_guard_keeps_a_margin_at_the_minimum_window() {
    let fixture = support::AppFixture::new();

    let mut app = fixture.start();
    app.wait_for("id:welcome").expect("welcome");
    app.press("label:New file").expect("new draft");
    app.wait_for("label:Markdown source")
        .expect("the draft editor");
    app.type_text("label:Markdown source", "Draft")
        .expect("edit the draft");
    app.wait_for("id:title-dirty").expect("the dirty mark");

    app.set_viewport(nsh_core::Size::new(
        Points(mt_app::ui::tokens::WINDOW_MIN_W),
        Points(mt_app::ui::tokens::WINDOW_MIN_H),
    ))
    .expect("the minimum viewport");
    app.settle();
    app.press_key("mod+w").expect("press Ctrl+W");
    app.wait_for("id:guard-card").expect("the close guard");
    app.settle();

    let margin = mt_app::ui::tokens::SPACE_5;
    let height = mt_app::ui::tokens::WINDOW_MIN_H;
    // At the declared minimum the card reaches its maximum width; a narrower
    // viewport proves it shrinks with the window instead of overflowing.
    for width in [mt_app::ui::tokens::WINDOW_MIN_W, 700.0] {
        app.set_viewport(nsh_core::Size::new(Points(width), Points(height)))
            .expect("a viewport at or below the minimum width");
        app.settle();
        let card = bounds(&app, "guard-card");
        let expected = mt_app::ui::tokens::CONSENT_CARD_MAX_W.min(width - 2.0 * margin);
        assert!(
            (card.size.width.0 - expected).abs() < 0.5,
            "the guard card is {expected} wide at {width}: {card:?}"
        );
        assert!(
            card.origin.x.0 >= margin - 0.5
                && card.origin.x.0 + card.size.width.0 <= width - margin + 0.5,
            "the guard card sits inside the window's margins at {width}: {card:?}"
        );
        assert!(
            card.origin.y.0 >= -0.5 && card.origin.y.0 + card.size.height.0 <= height + 0.5,
            "the guard card fits the minimum height: {card:?}"
        );
    }
}
