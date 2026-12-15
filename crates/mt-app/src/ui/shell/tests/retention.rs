use nsh_core::{NodeId, WorkCounts};

use super::*;

/// What a transition cost, as the engine's work counters differ from before
/// it: counts that depend on the app and its input alone, so a test holds
/// them to a number where a timing would vary with the machine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Work {
    commits: u64,
    mount_items: u64,
    text_measures: u64,
}

fn work(app: &Headless) -> WorkCounts {
    app.work_counts()
        .expect("the engine answers with its work counts")
}

fn since(before: WorkCounts, after: WorkCounts) -> Work {
    Work {
        commits: after.commits.saturating_sub(before.commits),
        mount_items: after.mount_items.saturating_sub(before.mount_items),
        text_measures: after.text_measures.saturating_sub(before.text_measures),
    }
}

/// The mount items one editor remount adds on this fixture's 300-line
/// document, as the negative control at the end of this module measures it.
/// Every transition's bound below it, so a regression that remounts the
/// editor fails instead of fitting the bound.
const EDITOR_REMOUNT_MOUNT_ITEMS: u64 = 2_000;

/// What one Goal 21 transition may mount, measured on this fixture: 90 and
/// 254 for the breakpoint crossings, 149–963 for the Settings round trip and
/// the language switch. The rail re-keys on a breakpoint or a language, which
/// is the crossing's own cost; the editor's subtree (a remount) is not in it.
const CROSSING_MAX_MOUNT_ITEMS: u64 = 400;
const OVERLAY_MAX_MOUNT_ITEMS: u64 = 1_100;

const _: () = assert!(
    CROSSING_MAX_MOUNT_ITEMS < EDITOR_REMOUNT_MOUNT_ITEMS,
    "a crossing's bound lies below one editor remount"
);
const _: () = assert!(
    OVERLAY_MAX_MOUNT_ITEMS < EDITOR_REMOUNT_MOUNT_ITEMS,
    "the overlay's bound lies below one editor remount"
);

/// A crossing re-wraps the visible lines (2 and 101 measured). A remount
/// reads none of them when the text measure cache holds the text, so this
/// bounds the re-wrap only; [`CROSSING_MAX_MOUNT_ITEMS`] is what catches a
/// remount.
const MAX_TEXT_MEASURES: u64 = 160;

/// What the Settings page costs in commits, opened and closed (4 and 2
/// measured; a headless focus hand-off may split into one more commit, so a
/// second round trip is held to this bound rather than to equal counts).
const OVERLAY_MAX_COMMITS: u64 = 6;

#[test]
fn returning_from_settings_keeps_the_room_mounted_in_place() {
    use nsh_core::MountItem;

    let mut app = recovery_probe();
    let batches = capture_batches(&mut app);
    press(&mut app, "probe-show-recovery");
    let ids = ["recovery-banner-slot", "document-slot"];
    let before = ids.map(|id| node(&app, id).id);
    // Let the banner's entry finish before Settings opens: the return
    // must not animate it again.
    app.settle();
    let _ = batches.try_iter().count();
    press(&mut app, "title-settings");
    press(&mut app, "title-menu-settings");
    app.wait_for("id:settings-page").expect("the Settings page");
    press_and_catch_up(&mut app, "id:settings-close");
    app.catch_up();

    let after = ids.map(|id| node(&app, id).id);
    let returned: Vec<_> = batches.try_iter().collect();
    let animated = returned.iter().flatten().any(
        |item| matches!(item, MountItem::LayoutAnimation(animation) if animation.update.is_some()),
    );
    assert!(
        before == after && !animated,
        "returning from Settings must keep the room mounted without reflow: \
         before={before:?} after={after:?} animated={animated}"
    );
}

/// The retention fixture: short numbered lines, so the viewport's place
/// is readable from a row's y and no crossing re-wraps them.
fn retention_path() -> std::path::PathBuf {
    probe_file("shell-retention", "retention.md", || {
        let mut text = String::from("# Retention plan\n\n");
        for index in 0..300 {
            text.push_str(&format!("line {index}\n"));
        }
        text
    })
}

/// A long document in the app's live shell: the editor-retention proofs
/// read a numbered row to place the viewport and plain text to place the
/// caret and the selection.
#[component]
fn RetentionProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(retention_path());
    let presence = notices::StatusPresence::new(state.clone());
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(shell_root(state.clone(), presence))
}

fn retention_app(width: f32) -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<RetentionProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the retention probe");
    app.set_viewport(nsh_core::Size::new(Points(width), Points(900.0)))
        .expect("the retention window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    app
}

/// Opens the Settings page through the title row's glyph.
fn visit_settings(app: &mut Headless) {
    press_settled(app, "title-settings");
    app.wait_for("id:title-menu-settings")
        .expect("the Settings row");
    press_settled(app, "title-menu-settings");
    app.wait_for("id:settings-page").expect("the Settings page");
}

/// One Press event, then settle: the driver's three-event press can land in
/// one commit or split its transient pressed style into another, so the
/// work-count proofs drive the control with the one event it acts on.
fn press_settled(app: &mut Headless, id: &str) {
    crate::ui::test_support::press_without_settling(app, &format!("id:{id}"));
    app.catch_up();
    app.settle();
}

fn leave_settings(app: &mut Headless) {
    press_settled(app, "settings-close");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("the Settings page closes");
}

/// Waits until the shell is laid out at `width`: the breakpoint's own
/// source of truth, measured from the window.
fn wait_for_shell_width(app: &mut Headless, width: f32) {
    app.wait_until(
        "the shell at the new width",
        Duration::from_secs(5),
        |screen| {
            screen.layout_nodes().iter().any(|node| {
                node.test_id.as_deref() == Some("shell")
                    && (node.bounds.size.width.0 - width).abs() <= 0.5
            })
        },
    )
    .unwrap_or_else(|why| panic!("the shell at {width}: {why}"));
}

/// The topmost numbered fixture row inside the editor, and its y: the
/// viewport's scroll offset in a document whose short lines never wrap.
fn top_numbered_row(app: &Headless) -> (String, f32) {
    let editor = node(app, "source-editor").bounds;
    let mut rows: Vec<_> = app
        .screen()
        .layout_nodes()
        .into_iter()
        .filter(|node| {
            node.text.as_ref().is_some_and(|text| {
                text.text.text.strip_prefix("line ").is_some_and(|index| {
                    !index.is_empty() && index.chars().all(|c| c.is_ascii_digit())
                })
            })
        })
        .filter(|node| {
            node.bounds.origin.y.0 >= editor.origin.y.0 - 0.5
                && node.bounds.origin.y.0 < editor.origin.y.0 + editor.size.height.0
        })
        .collect();
    rows.sort_by(|a, b| a.bounds.origin.y.0.total_cmp(&b.bounds.origin.y.0));
    let row = rows
        .first()
        .unwrap_or_else(|| panic!("a numbered row is visible: {:?}", app.screen().texts()));
    (
        row.text.as_ref().expect("a text row").text.text.to_string(),
        row.bounds.origin.y.0,
    )
}

/// Whether the editor lays out `want` as a row's whole text. A covered
/// editor is hidden with `visibility`, so Headless leaves it out of the
/// showing texts; its laid-out rows stay.
fn laid_out_text(app: &Headless, want: &str) -> bool {
    let nodes = app.screen().layout_nodes();
    let Some(editor) = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("source-editor"))
    else {
        return false;
    };
    nodes.iter().any(|node| {
        node.text
            .as_ref()
            .is_some_and(|text| text.text.text == want)
            && inside(&nodes, node.id, editor.id)
    })
}

/// Whether `id` sits anywhere under `ancestor`.
fn inside(nodes: &[LayoutNode], mut id: NodeId, ancestor: NodeId) -> bool {
    while let Some(node) = nodes.iter().find(|node| node.id == id) {
        if node.parent == ancestor {
            return true;
        }
        if node.parent == id {
            return false;
        }
        id = node.parent;
    }
    false
}

/// Done-when 5, Settings half: the caret, the selection, the scroll offset
/// and the undo history survive opening and closing Settings, on the same
/// editor node.
#[test]
fn settings_round_trip_keeps_the_editor_and_its_state() {
    let mut app = retention_app(1440.0);
    let editor = node(&app, "source-editor").id;

    // Line 2 is plain text: no heading or punctuation decoration can
    // split the row the assertions read.
    app.press_key("ctrl+home").expect("the document start");
    app.press_key("down").expect("to the blank line");
    app.press_key("down").expect("to line 2");
    app.type_text("id:source-editor", "P")
        .expect("type at line 2's start");
    app.press_key("home").expect("the line start");
    app.press_key("right").expect("after the typed character");
    app.press_key("shift+right")
        .expect("select the fixture line's first character");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the fixture line with the typed prefix");

    let before = work(&app);
    visit_settings(&mut app);
    let opened = since(before, work(&app));
    assert!(
        opened.mount_items <= OVERLAY_MAX_MOUNT_ITEMS && opened.commits <= OVERLAY_MAX_COMMITS,
        "opening Settings mounts its page, not the document again: {} mount items and {} \
         commits (an editor remount adds {EDITOR_REMOUNT_MOUNT_ITEMS})",
        opened.mount_items,
        opened.commits
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "opening Settings must not rebuild the source editor"
    );
    // The covered editor is read-only under the page: the driver may
    // still reach it, but its text and undo history must not change.
    // The page's own keystroke is checked first, while its focus is
    // certain.
    app.press_key("q").expect("a key meant for the page");
    assert!(
        laid_out_text(&app, "Pline 0"),
        "the page's keystroke reached the covered document"
    );
    // Either the driver declines to reach a hidden editor or the
    // read-only refusal stops the edit; both must leave the text alone.
    let _ = app.type_text("id:source-editor", "q");
    assert!(
        laid_out_text(&app, "Pline 0"),
        "an injection into the covered editor changed the document"
    );
    app.press_key("mod+z").expect("an undo meant for the page");
    assert!(
        laid_out_text(&app, "Pline 0"),
        "an undo meant for the page changed the covered document"
    );
    let before = work(&app);
    leave_settings(&mut app);
    let closed = since(before, work(&app));
    assert!(
        closed.mount_items <= OVERLAY_MAX_MOUNT_ITEMS && closed.commits <= OVERLAY_MAX_COMMITS,
        "closing Settings mounts the room again, not the document: {} mount items and {} \
         commits",
        closed.mount_items,
        closed.commits
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "closing Settings must not rebuild the source editor"
    );
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the document is unchanged while Settings was open");

    // The selection and the caret survived: typing replaces the selected
    // `l` in place, leaving `PXine 0`.
    app.type_text("id:source-editor", "X")
        .expect("type over the selection");
    app.wait_for("id:source-editor >> text:/^PXine 0$/")
        .expect("the caret and selection survived Settings");

    // The undo history survived: one undo takes the X back, and a second
    // takes back the P typed before Settings — the old stack crossed.
    app.press_key("mod+z").expect("undo the edit");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the first undo survived Settings");
    app.press_key("mod+z").expect("undo the pre-Settings edit");
    app.wait_for("id:source-editor >> text:/^line 0$/")
        .expect("the pre-Settings undo history survived");

    // The scroll offset survived: the same row sits at the same y after a
    // second round trip.
    app.scroll("id:source-editor", px(700.0))
        .expect("scroll the editor");
    let scrolled = top_numbered_row(&app);
    assert_ne!(
        scrolled.0, "line 0",
        "the test must scroll away from the document start"
    );
    let before = work(&app);
    visit_settings(&mut app);
    let reopened = since(before, work(&app));
    let before = work(&app);
    leave_settings(&mut app);
    let reclosed = since(before, work(&app));
    assert!(
        reopened.commits <= OVERLAY_MAX_COMMITS && reclosed.commits <= OVERLAY_MAX_COMMITS,
        "the second round trip costs no more than the commit bound: {} and {} commits",
        reopened.commits,
        reclosed.commits
    );
    assert!(
        reopened.mount_items <= OVERLAY_MAX_MOUNT_ITEMS
            && reclosed.mount_items <= OVERLAY_MAX_MOUNT_ITEMS,
        "the second round trip mounts no more than the first: {} and {} mount items",
        reopened.mount_items,
        reclosed.mount_items
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "the second round trip keeps the same editor"
    );
    let returned = top_numbered_row(&app);
    assert!(
        returned.0 == scrolled.0 && (returned.1 - scrolled.1).abs() <= 0.5,
        "the scroll offset survived Settings: {scrolled:?} -> {returned:?}"
    );
}

/// Done-when 5, language half: a language switch inside Settings rebuilds
/// the copy, not the mounted editor, so the caret, the selection, the
/// scroll offset and the undo history cross the switch.
#[test]
fn a_language_switch_inside_settings_keeps_the_editor_and_its_state() {
    let mut app = retention_app(1440.0);
    let editor = node(&app, "source-editor").id;

    // Line 2 is plain text, as in the Settings half.
    app.press_key("ctrl+home").expect("the document start");
    app.press_key("down").expect("to the blank line");
    app.press_key("down").expect("to line 2");
    app.type_text("id:source-editor", "P")
        .expect("type at line 2's start");
    app.press_key("home").expect("the line start");
    app.press_key("right").expect("after the typed character");
    app.press_key("shift+right")
        .expect("select the fixture line's first character");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the fixture line with the typed prefix");

    app.scroll("id:source-editor", px(700.0))
        .expect("scroll the editor");
    let scrolled = top_numbered_row(&app);
    assert_ne!(
        scrolled.0, "line 0",
        "the test must scroll away from the document start"
    );

    visit_settings(&mut app);
    let before = work(&app);
    press_and_catch_up(&mut app, "id:settings-language-chinese");
    app.wait_for("id:settings-page >> text:设置")
        .expect("the Settings copy in Chinese");
    app.wait_for_gone("id:settings-page >> text:Settings", Duration::from_secs(5))
        .expect("the English Settings copy is gone");
    // The title row stays visible above the page: it is a second copy region,
    // rebuilt from the new language while the editor waits below.
    app.wait_for("id:title-settings >> text:设置")
        .expect("the title row's Settings copy in Chinese");
    app.wait_for("id:title-review >> text:审查")
        .expect("the title row's Review copy in Chinese");
    let switched = since(before, work(&app));
    assert!(
        switched.mount_items <= OVERLAY_MAX_MOUNT_ITEMS,
        "a language switch rebuilds the copy, not the document: {} mount items \
         (an editor remount adds {EDITOR_REMOUNT_MOUNT_ITEMS})",
        switched.mount_items
    );
    assert!(
        switched.text_measures <= MAX_TEXT_MEASURES,
        "a language switch measures its own copy, not the document: {} text measures",
        switched.text_measures
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "a language switch inside Settings must not rebuild the source editor"
    );

    leave_settings(&mut app);
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "closing Settings after a language switch keeps the same editor"
    );
    let returned = top_numbered_row(&app);
    assert!(
        returned.0 == scrolled.0 && (returned.1 - scrolled.1).abs() <= 0.5,
        "the scroll offset survived the language switch: {scrolled:?} -> {returned:?}"
    );

    // The selection crossed the switch: typing replaces the selected `l`.
    app.type_text("id:source-editor", "X")
        .expect("type over the selection");
    app.wait_for("id:source-editor >> text:/^PXine 0$/")
        .expect("the caret and selection survived the language switch");
    app.press_key("mod+z").expect("undo the edit");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the first undo survived the language switch");
    app.press_key("mod+z").expect("undo the pre-switch edit");
    app.wait_for("id:source-editor >> text:/^line 0$/")
        .expect("the pre-switch undo history survived");
}

/// Done-when 5, breakpoint half: crossing 1280 and 1040 points re-lays
/// the room out on the same editor, keeping the caret, the selection, the
/// undo history and the scroll offset.
#[test]
fn crossing_the_breakpoints_keeps_the_editor_and_its_state() {
    let mut app = retention_app(1440.0);
    let editor = node(&app, "source-editor").id;
    let wide_origin = node(&app, "source-editor").bounds.origin.x.0;

    app.press_key("ctrl+home").expect("the document start");
    app.press_key("down").expect("to the blank line");
    app.press_key("down").expect("to line 2");
    app.type_text("id:source-editor", "P")
        .expect("type at line 2's start");
    app.press_key("home").expect("the line start");
    app.press_key("right").expect("after the typed character");
    app.press_key("shift+right")
        .expect("select the fixture line's first character");

    // Wide -> Medium: across 1280.
    let before = work(&app);
    app.set_viewport(nsh_core::Size::new(Points(1200.0), Points(900.0)))
        .expect("the 1200 point window");
    wait_for_shell_width(&mut app, 1200.0);
    let wide_to_medium = since(before, work(&app));
    assert!(
        wide_to_medium.mount_items <= CROSSING_MAX_MOUNT_ITEMS
            && wide_to_medium.text_measures <= MAX_TEXT_MEASURES,
        "crossing 1280 re-lays the room out, not the document: {} mount items and {} text \
         measures (an editor remount adds {EDITOR_REMOUNT_MOUNT_ITEMS})",
        wide_to_medium.mount_items,
        wide_to_medium.text_measures
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "crossing 1280 must not rebuild the source editor"
    );
    app.type_text("id:source-editor", "X")
        .expect("type over the selection");
    app.wait_for("id:source-editor >> text:/^PXine 0$/")
        .expect("the selection survived the 1280 crossing");
    app.press_key("mod+z").expect("undo the edit");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the first undo survived the 1280 crossing");
    app.press_key("mod+z").expect("undo the pre-crossing edit");
    app.wait_for("id:source-editor >> text:/^line 0$/")
        .expect("the pre-crossing undo history survived");

    // A pre-1040 edit at the caret and the selection the crossing must
    // carry; the undos that take them back happen after the crossing.
    // The edit's row is read from the layout, so the proof does not
    // depend on where the previous undo left the caret.
    app.type_text("id:source-editor", "Z")
        .expect("type before the 1040 crossing");
    let nodes = app.screen().layout_nodes();
    let editor_node = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("source-editor"))
        .expect("the source editor");
    let marked = nodes
        .iter()
        .filter(|node| inside(&nodes, node.id, editor_node.id))
        .filter_map(|node| node.text.as_ref().map(|text| text.text.text.clone()))
        .find(|text| text.contains('Z') && !text.contains('\n'))
        .expect("the pre-1040 edit on screen");
    app.press_key("home").expect("the line start");
    app.press_key("right").expect("after the first character");
    app.press_key("shift+right")
        .expect("select the second character");

    app.scroll("id:source-editor", px(700.0))
        .expect("scroll the editor");
    let scrolled = top_numbered_row(&app);
    assert_ne!(
        scrolled.0, "line 0",
        "the test must scroll away from the document start"
    );

    // Medium -> Narrow: across 1040.
    let before = work(&app);
    app.set_viewport(nsh_core::Size::new(Points(1000.0), Points(900.0)))
        .expect("the 1000 point window");
    wait_for_shell_width(&mut app, 1000.0);
    let medium_to_narrow = since(before, work(&app));
    assert!(
        medium_to_narrow.mount_items <= CROSSING_MAX_MOUNT_ITEMS
            && medium_to_narrow.text_measures <= MAX_TEXT_MEASURES,
        "crossing 1040 re-lays the room out, not the document: {} mount items and {} text \
         measures (an editor remount adds {EDITOR_REMOUNT_MOUNT_ITEMS})",
        medium_to_narrow.mount_items,
        medium_to_narrow.text_measures
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "crossing 1040 must not rebuild the source editor"
    );
    let narrow_origin = node(&app, "source-editor").bounds.origin.x.0;
    assert!(
        (narrow_origin - wide_origin).abs() > 1.0,
        "the breakpoint must re-lay the editor out: x {wide_origin} -> {narrow_origin}"
    );
    let narrow = top_numbered_row(&app);
    assert!(
        narrow.0 == scrolled.0 && (narrow.1 - scrolled.1).abs() <= 0.5,
        "the scroll offset survived the 1040 crossing: {scrolled:?} -> {narrow:?}"
    );

    // The caret, the selection and the undo history crossed 1040: the
    // selection placed before the crossing replaces in place without
    // moving the caret, and the two undos take back this edit and the
    // edit typed before the crossing.
    let original: String = marked
        .chars()
        .filter(|character| *character != 'Z')
        .collect();
    app.type_text("id:source-editor", "N")
        .expect("type over the selection");
    assert!(
        !laid_out_text(&app, &marked),
        "the pre-1040 selection replaced in place: {marked:?}"
    );
    app.press_key("mod+z").expect("undo the 1040 edit");
    assert!(
        laid_out_text(&app, &marked),
        "the post-crossing undo restored {marked:?}"
    );
    app.press_key("mod+z").expect("undo the pre-1040 edit");
    assert!(
        laid_out_text(&app, &original),
        "the pre-1040 undo history crossed: {original:?}"
    );

    // The typing moved the caret's line; scroll again and take this as
    // the offset the last crossing must keep.
    app.scroll("id:source-editor", px(700.0))
        .expect("scroll the editor again");
    let rescrolled = top_numbered_row(&app);
    assert_ne!(
        rescrolled.0, "line 0",
        "the test must scroll away from the document start again"
    );

    // Narrow -> Wide: across both breakpoints at once.
    let before = work(&app);
    app.set_viewport(nsh_core::Size::new(Points(1300.0), Points(900.0)))
        .expect("the 1300 point window");
    wait_for_shell_width(&mut app, 1300.0);
    let narrow_to_wide = since(before, work(&app));
    assert!(
        narrow_to_wide.mount_items <= CROSSING_MAX_MOUNT_ITEMS
            && narrow_to_wide.text_measures <= MAX_TEXT_MEASURES,
        "crossing 1280 upward re-lays the room out, not the document: {} mount items and {} \
         text measures (an editor remount adds {EDITOR_REMOUNT_MOUNT_ITEMS})",
        narrow_to_wide.mount_items,
        narrow_to_wide.text_measures
    );
    assert_eq!(
        node(&app, "source-editor").id,
        editor,
        "crossing 1280 upward must not rebuild the source editor"
    );
    let wide = top_numbered_row(&app);
    assert!(
        wide.0 == rescrolled.0 && (wide.1 - rescrolled.1).abs() <= 0.5,
        "the scroll offset survived the 1280 upward crossing: {rescrolled:?} -> {wide:?}"
    );
}

/// The retention proof's negative control: a row keyed by a generation
/// remounts the document, as a re-keyed shell did before this lane.
#[component]
fn EditorRebuildProbe() -> impl IntoElement {
    let state = AppState::new();
    state.open_file(retention_path());
    let generation = signal(0u64);
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(control("probe-rebuild-editor", &state, move |_| {
            generation.update(|generation| *generation += 1);
        }))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex_col()
                .child(each(
                    move || vec![generation.get()],
                    |generation| *generation,
                    {
                        let state = state.clone();
                        move |_, _| {
                            view()
                                .w_full()
                                .h(relative(1.0))
                                .child(document::column(state.clone()))
                        }
                    },
                )),
        )
}

/// Sensitivity of the two proofs above: on a rebuilt editor the same
/// probes read a lost caret, selection and scroll offset, so the retention
/// tests would fail if the shell (or the document row) were re-keyed.
#[test]
fn a_rebuilt_editor_loses_the_state_the_retention_proofs_watch() {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<EditorRebuildProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    let mut app = Headless::start(config).expect("start the rebuild probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the rebuild window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    let first = node(&app, "source-editor").id;

    app.press_key("ctrl+home").expect("the document start");
    app.press_key("down").expect("to the blank line");
    app.press_key("down").expect("to line 2");
    app.type_text("id:source-editor", "P")
        .expect("type at line 2's start");
    app.press_key("home").expect("the line start");
    app.press_key("right").expect("after the typed character");
    app.press_key("shift+right")
        .expect("select the fixture line's first character");
    app.wait_for("id:source-editor >> text:/^Pline 0$/")
        .expect("the caret and selection are placed");
    let top = top_numbered_row(&app);
    app.scroll("id:source-editor", px(700.0))
        .expect("scroll the editor");
    let scrolled = top_numbered_row(&app);
    assert!(
        scrolled.0 != top.0,
        "the test must scroll away from the document start"
    );

    press(&mut app, "probe-rebuild-editor");
    app.wait_for("id:source-editor")
        .expect("the rebuilt source editor");
    let second = node(&app, "source-editor").id;
    let reset = top_numbered_row(&app);
    app.type_text("id:source-editor", "X")
        .expect("type where the selection was");
    let replaced = app
        .screen()
        .matches("id:source-editor >> text:/^PXine 0$/")
        .expect("read the rebuilt editor");
    app.press_key("mod+z")
        .expect("an undo on the rebuilt editor");
    let undone = app
        .screen()
        .matches("id:source-editor >> text:/^line 0$/")
        .expect("read the rebuilt editor after the undo");
    assert!(
        first != second && reset.0 == top.0 && !replaced && !undone,
        "the negative control must rebuild the editor ({first} -> {second}) and lose the \
         selection, scroll offset and undo history the retention proofs watch \
         (top row: {top:?} -> {reset:?}, replaced: {replaced}, undone: {undone})"
    );
}

/// The work-count bounds' sensitivity: a rebuilt editor costs more mount
/// items than any Goal 21 transition may, so a regression that remounts the
/// editor fails those bounds rather than fitting them.
#[test]
fn an_editor_remount_costs_more_than_the_retention_bounds() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<EditorRebuildProbe>().tokens(tokens::theme()),
    ))
    .expect("start the rebuild probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the rebuild window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    app.settle();

    let before = work(&app);
    press(&mut app, "probe-rebuild-editor");
    app.wait_for("id:source-editor")
        .expect("the rebuilt source editor");
    let rebuilt = since(before, work(&app));
    assert!(
        rebuilt.mount_items >= EDITOR_REMOUNT_MOUNT_ITEMS,
        "the negative control remounts the document: {} mount items, at least \
         {EDITOR_REMOUNT_MOUNT_ITEMS} expected",
        rebuilt.mount_items
    );
}
