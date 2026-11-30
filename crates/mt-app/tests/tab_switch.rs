//! Switching tabs must rebuild the document surface for the newly active tab.

use std::time::Duration;

mod support;

#[test]
fn switching_tabs_swaps_the_document_surface() {
    let dir = tempfile::tempdir().expect("temp dir");
    let fixture = support::AppFixture::new();
    let first = dir.path().join("first.md");
    let second = dir.path().join("second.md");
    let third = dir.path().join("third.md");
    std::fs::write(&first, "# First heading\n").expect("write first");
    std::fs::write(&second, "# Second heading\n").expect("write second");
    std::fs::write(&third, "# Third heading\n").expect("write third");

    let mut app = fixture.start_with(support::Start::new().viewport(1440.0, 900.0).open(&first));

    app.wait_for("text:# First heading")
        .expect("first document");
    app.wait_for("label:Markdown source")
        .expect("first source editor");

    // The folder's second file opens from the palette (Ctrl+P), the way the
    // rail's file list opens it: a normal tab beside the first.
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input")
        .expect("the palette's line");
    app.type_text("id:palette-input", "second")
        .expect("filter to second.md");
    app.submit("id:palette-input").expect("open second.md");
    app.wait_for("text:# Second heading")
        .expect("second document replaces the first");
    app.wait_for_gone("text:# First heading", Duration::from_secs(5))
        .expect("first document surface is gone");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        2,
        "both open files have a close action in the sidebar"
    );

    // Every open is a normal tab: a third file from the palette keeps all
    // three open (no hidden replacement slot).
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-input").expect("the palette");
    app.type_text("id:palette-input", "third")
        .expect("filter to third.md");
    app.submit("id:palette-input").expect("open third.md");
    app.wait_for("text:# Third heading")
        .expect("third document");
    assert_eq!(
        app.screen().count("id:rail-close").expect("selector"),
        3,
        "the third file opens beside the others"
    );

    // The titlebar control resolves the active tab when pressed, not the
    // tab (or welcome screen) available when the titlebar mounted.
    app.press("id:title-view").expect("choose Split");
    app.press("id:title-view").expect("choose Preview");
    app.wait_for("id:stage-dock >> id:preview-column")
        .expect("the preview takes the dock");
    app.wait_until("source screen closes", Duration::from_secs(5), |screen| {
        screen.layout_nodes().iter().any(|node| {
            node.test_id.as_deref() == Some("stage-source") && node.bounds.size.width.0 == 0.0
        })
    })
    .expect("the active tab's source screen is hidden");
    app.wait_for("text:Third heading")
        .expect("the active tab's preview");
}
