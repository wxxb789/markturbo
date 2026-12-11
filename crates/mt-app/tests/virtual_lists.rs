//! The two unbounded lists are virtualized: the sidebar's workspace tree and
//! the command palette's result rows mount the rows near their viewport, not
//! the whole vault, and scrolling and the keyboard still land on the right
//! row.

use std::time::Duration;

use mt_app::ui::tokens;
use nsh_core::{
    Size,
    geometry::px,
    platform::{Idiom, Os},
};
use nsh_engine::Points;
use nsh_testing::{Headless, Screen};

mod support;

const WAIT: Duration = Duration::from_secs(20);
const WIDE: Size<Points> = Size::new(Points(1440.0), Points(900.0));

/// Waits until the app's own window fills `viewport`: until it mounts,
/// `set_viewport` would resize the hidden host instead.
fn open_window(app: &mut Headless, viewport: Size<Points>) {
    app.wait_for("id:title-view")
        .expect("the app's window mounts");
    app.set_viewport(viewport).expect("set the viewport");
    app.wait_until("the workspace fills the viewport", WAIT, |screen| {
        screen.layout_nodes().iter().any(|node| {
            node.test_id.as_deref() == Some("workspace") && node.bounds.size.width == viewport.width
        })
    })
    .expect("the visible window takes the viewport");
}

/// Waits until the title row names `want` as the active document.
fn wait_for_title(app: &mut Headless, want: &str) {
    app.wait_until(
        &format!("the title row to read {want}"),
        WAIT,
        |screen: &Screen| {
            screen.layout_nodes().iter().any(|node| {
                node.test_id.as_deref() == Some("title-file-name")
                    && node
                        .text
                        .as_ref()
                        .is_some_and(|text| text.text.text == want)
            })
        },
    )
    .unwrap_or_else(|why| panic!("{why}: on screen {:?}", app.screen().texts()));
}

/// A vault of `count` numbered Markdown files; `index` is its first row.
fn vault(count: usize, prefix: &str) -> tempfile::TempDir {
    let vault = tempfile::tempdir().expect("vault");
    for index in 0..count {
        let path = vault.path().join(format!("{prefix}-{index:04}.md"));
        std::fs::write(&path, format!("# Note {index}\n")).expect("write the vault");
    }
    vault
}

fn desktop() -> support::Start {
    support::Start::new().os(Os::Windows).idiom(Idiom::Desktop)
}

#[test]
fn the_tree_mounts_the_visible_rows_of_a_thousand_file_vault() {
    let fixture = support::AppFixture::new();
    let vault = vault(1000, "note");
    let mut app = fixture.start_with(
        desktop()
            .manual_clock()
            .open(vault.path().join("note-0500.md")),
    );
    open_window(&mut app, WIDE);
    app.wait_until("the sidebar opens", WAIT, |screen| {
        screen.layout_nodes().iter().any(|node| {
            node.test_id.as_deref() == Some("sidebar")
                && node.bounds.size.width.0 == tokens::SIDEBAR_W
        })
    })
    .expect("the expanded sidebar");
    app.wait_for("role:button[note-0000.md]")
        .expect("the vault's first row");

    let mounted = |app: &Headless| app.screen().count("id:sidebar-file").expect("selector");
    let window = mounted(&app);
    assert!(
        window >= 2,
        "the rows at the viewport are mounted: {window}"
    );
    assert!(
        window <= 120,
        "the tree mounts the rows near the viewport, not the vault's thousand: {window}"
    );
    assert!(
        !app.screen().matches("text:note-0999.md").expect("selector"),
        "a row beyond the viewport is not mounted: {:?}",
        app.screen().texts()
    );
    let before = app.work_counts().expect("the engine's work counts");

    app.scroll("id:sidebar-tree", px(30_000.0))
        .expect("scroll the tree to its end");
    app.wait_until("the last row mounts", WAIT, |screen| {
        screen.matches("role:button[note-0999.md]").unwrap_or(false)
    })
    .expect("the last row mounts after scrolling");
    let scrolled = mounted(&app);
    let after = app.work_counts().expect("the engine's work counts");
    assert!(
        scrolled <= 120,
        "the mounted window stays bounded while scrolling: {scrolled}"
    );
    assert!(
        after.mount_items > before.mount_items,
        "the scroll mounted the rows that entered the viewport: {} -> {}",
        before.mount_items,
        after.mount_items
    );
    println!(
        "sidebar tree with 1000 entries: mounted {window} -> {scrolled} rows; \
         mount items {} -> {}",
        before.mount_items, after.mount_items
    );

    app.press("role:button[note-0999.md]")
        .expect("press the last row");
    wait_for_title(&mut app, "note-0999.md");
    app.wait_for("id:source-editor >> text:# Note 999")
        .expect("the pressed row's document opens");
}

/// A workspace of five hundred files: the palette mounts the rows near its
/// viewport, and the keyboard's highlight scrolls its row into them.
#[test]
fn the_palette_mounts_the_visible_rows_and_its_highlight_scrolls() {
    let fixture = support::AppFixture::new();
    let workspace = vault(500, "file");
    let mut app = fixture.start_with(desktop().open(workspace.path()));
    app.wait_for("id:workspace-home").expect("the workspace");
    app.wait_for("role:button[file-0000.md]")
        .expect("the tree lists the workspace");

    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-rows").expect("the rows");
    app.wait_for("id:palette-row >> text:file-0000.md")
        .expect("the first row");
    let mounted = app.screen().count("id:palette-row").expect("selector");
    assert!(
        mounted >= 2,
        "the rows at the viewport are mounted: {mounted}"
    );
    assert!(
        mounted <= 40,
        "the palette mounts the rows near its viewport, not two hundred: {mounted}"
    );
    assert!(
        !app.screen()
            .matches("id:palette-row >> text:file-0199.md")
            .expect("selector"),
        "a row beyond the viewport is not mounted: {:?}",
        app.screen().texts()
    );

    for _ in 0..12 {
        app.press_key("down").expect("step the highlight");
    }
    app.wait_for("id:palette-row >> text:file-0012.md")
        .expect("the highlighted row scrolled into the mounted window");
    assert_eq!(
        app.screen()
            .span_style("id:palette-row >> text:file-0012.md")
            .expect("the highlighted row's label")
            .color,
        tokens::LIGHT.ink,
        "the twelfth step highlights the twelfth row"
    );

    app.submit("id:palette-input")
        .expect("open the highlighted row");
    app.wait_for("id:source-editor >> text:# Note 12")
        .expect("the highlighted file opens");
}

/// The y of the view `selector` names, as laid out.
fn top_of(app: &Headless, selector: &str) -> f32 {
    let id = app.screen().id(selector).expect("the named view");
    app.screen()
        .layout_nodes()
        .iter()
        .find(|node| node.id == id)
        .expect("the named view is laid out")
        .bounds
        .origin
        .y
        .0
}

/// A new filter is a new list: it starts at its own first row, whatever
/// offset the old results were scrolled to, and a recycled row carries no
/// highlight from the row it showed before.
#[test]
fn filtering_the_palette_returns_to_the_top_of_its_results() {
    let fixture = support::AppFixture::new();
    let workspace = vault(500, "file");
    let mut app = fixture.start_with(desktop().open(workspace.path()));
    app.wait_for("id:workspace-home").expect("the workspace");
    app.press_key("mod+p").expect("open the palette");
    app.wait_for("id:palette-row >> text:file-0000.md")
        .expect("the first row");
    app.settle();
    let top = top_of(&app, "id:palette-row >> text:file-0000.md");

    for _ in 0..30 {
        app.press_key("down").expect("step the highlight");
    }
    app.wait_for("id:palette-row >> text:file-0030.md")
        .expect("the stepped row is in the mounted window");
    assert!(
        !app.screen()
            .matches("id:palette-row >> text:file-0000.md")
            .expect("selector"),
        "the list scrolled away from its first row: {:?}",
        app.screen().texts()
    );

    app.type_text("id:palette-input", "file-00")
        .expect("filter the list");
    app.wait_for("id:palette-row >> text:file-0000.md")
        .expect("the filtered list starts at its own first row");
    let returned = top_of(&app, "id:palette-row >> text:file-0000.md");
    // Within a row of the baseline: the input's own line shifts the rows by
    // a little when it holds a query instead of nothing, while a list left
    // at the old offset would sit a whole viewport further up.
    assert!(
        (returned - top).abs() <= 8.0,
        "the filtered list is back at the top: {top} -> {returned}"
    );

    // A row the highlight sat on is recycled onto another result when the
    // filter changes: it must not carry the old highlight over.
    for _ in 0..5 {
        app.press_key("down").expect("step the highlight");
    }
    app.wait_for("id:palette-row >> text:file-0005.md")
        .expect("the stepped row");
    assert_eq!(
        app.screen()
            .span_style("id:palette-row >> text:file-0005.md")
            .expect("the highlighted row's label")
            .color,
        tokens::LIGHT.ink,
        "the fifth step highlights the fifth row"
    );
    app.clear("id:palette-input").expect("clear the filter");
    app.type_text("id:palette-input", "file-01")
        .expect("filter to another hundred rows");
    app.wait_for("id:palette-row >> text:file-0105.md")
        .expect("the recycled row shows the new result");
    assert!(
        !app.screen()
            .matches("id:palette-row >> text:file-0005.md")
            .expect("selector"),
        "the old result left the list: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen()
            .span_style("id:palette-row >> text:file-0105.md")
            .expect("the recycled row's label")
            .color,
        tokens::LIGHT.ink_rest,
        "the recycled row carries no highlight from its old result"
    );
}
