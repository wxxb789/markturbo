use nsh_base::editor::{EditorPosition, editor};
use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

use super::*;

const PROBE_LINE: f32 = 24.0;

fn mounted_probe_editor(tab: &Tab, editor_ref: &ComponentRef<Editor>) -> impl IntoElement {
    let tab = tab.clone();
    editor()
        .component_ref(editor_ref)
        .value(move || Some(tab.text.get()))
        .line_height(px(PROBE_LINE))
        .soft_wrap(true)
        .w(px(600.0))
        .h(px(400.0))
}

fn format_caret(api: &EditorApi) -> String {
    api.selections()
        .pop()
        .map(|selection| format!("caret:{}:{}", selection.head.line, selection.head.column))
        .unwrap_or_else(|| "caret:none".to_owned())
}

fn wait_for_view_prefix(
    app: &mut Headless,
    threshold: u32,
    expected_suffix: &str,
    failure_label: &str,
) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        app.catch_up();
        let shown = app
            .screen()
            .texts()
            .iter()
            .find(|text| text.starts_with("view:"))
            .cloned()
            .unwrap_or_default();
        let value = shown
            .strip_prefix("view:")
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|raw| raw.parse::<u32>().ok());
        if value.is_some_and(|v| v > threshold) && shown.contains(expected_suffix) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{failure_label}: {shown:?}"
        );
        app.next_frame(std::time::Duration::from_millis(25))
            .expect("the probe keeps running");
    }
}

/// Renders what the watcher recorded, so a headless test can see the
/// diagnostic the app deliberately keeps off its UI. The probe drives
/// the drain the app's ticker would.
#[component]
fn WatcherIssueProbe() -> impl IntoElement {
    let state = AppState::new();
    // A root that cannot be watched: the watcher is created (no root),
    // then the root watch fails and the diagnostic is recorded.
    let missing = std::env::temp_dir().join("markturbo-22b-no-such-folder");
    assert!(!missing.exists());
    state.watch_workspace_root(&missing);
    let shown = signal(SharedString::from(""));
    let drain_state = state.clone();
    let drain_shown = shown;
    state.spawn_task(async move {
        for _ in 0..200 {
            drain_state.disk_tick();
            if let Some(diagnostic) = drain_state.watcher_diagnostic() {
                drain_shown.set(SharedString::from(diagnostic));
                return;
            }
            request_animation_frame(|_| {}).await;
        }
    });
    let again_state = state.clone();
    view()
        .test_id("watcher-issue")
        .child(text(move || shown.get()))
        .child(
            view()
                .test_id("watcher-issue-drain")
                .on_press(move |_: &PressEvent| {
                    again_state.disk_tick();
                    shown.set(SharedString::from("drained again"));
                })
                .child(text(|| "Drain again")),
        )
}

#[test]
fn a_watcher_that_cannot_start_records_a_diagnostic_and_blocks_nothing() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<WatcherIssueProbe>()))
        .expect("start the probe");
    app.wait_for("text:/File watcher could not/")
        .expect("a failed root watch is recorded as a diagnostic");
    // The app stays usable: a drain with no watch is a no-op.
    app.press("id:watcher-issue-drain")
        .expect("drain again with no watch");
    app.wait_for("text:drained again")
        .expect("the next drain ran to completion");
}

/// A probe that opens one document outside any workspace, renders how many
/// document directories are watched, and closes that tab on a press.
#[component]
fn DocumentWatchProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("watched.md");
    std::fs::write(&path, "# watched\n").unwrap();
    let id = state.add_tab(mt_core::document::io::load(&path).unwrap());
    // The watch list is plain state, not a signal: the probe reads it
    // once now and again when the tab closes, and renders each reading.
    let watched = signal(SharedString::from(format!(
        "watched:{}",
        state.watched_document_directories().len()
    )));
    let close_state = state.clone();
    let close_watched = watched;
    let keep = directory.clone();
    view()
        .test_id("watch-scope")
        .child(text(move || watched.get()))
        .child(
            view()
                .test_id("close-watched")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    close_state.close_tab_now(id);
                    close_watched.set(SharedString::from(format!(
                        "watched:{}",
                        close_state.watched_document_directories().len()
                    )));
                })
                .child(text(|| "Close")),
        )
}

#[test]
fn a_tabs_document_directory_is_watched_until_the_last_tab_closes() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<DocumentWatchProbe>()))
        .expect("start the probe");
    app.wait_for("text:watched:1")
        .expect("the tab's directory is watched");
    app.press("id:close-watched").expect("close the tab");
    app.wait_for("text:watched:0")
        .expect("the last tab's directory loses its watch");
}

const ANCHOR_OLD: &str = "line zero\nline one\nline two\nline three\nline four\ntail\n";

/// Line 4 stays, but the four lines above it grow far past the caret's
/// old byte offset and far past the viewport: offset mapping would leave
/// the caret on line 0, and the old scroll offset cannot show line 4.
fn anchor_new() -> String {
    let long = "A".repeat(2_000);
    format!("{long}\n{long}\n{long}\n{long}\nline four\ntail\n")
}

/// Mounts one document's editor, sets a caret, adopts a new disk version,
/// and renders the caret read back after the anchor restore's frames.
#[component]
fn ReloadAnchorProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("anchor.md");
    std::fs::write(&path, ANCHOR_OLD).unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(id, editor_ref);
    let tab = state.tab_untracked(id).expect("the tab");
    let readback = signal(SharedString::from("caret:?"));
    let press_state = state.clone();
    let press_readback = readback;
    let press_tab = tab.clone();
    let keep = directory.clone();
    view()
        .test_id("anchor-probe")
        .child(mounted_probe_editor(&tab, &editor_ref))
        .child(
            view()
                .test_id("anchor-reload")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.set_selections(vec![EditorSelection::caret(EditorPosition::new(4, 1))]);
                    }
                    std::fs::write(&path, anchor_new()).unwrap();
                    let loaded = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, loaded);
                    let readback = press_readback;
                    press_state.spawn_task(async move {
                        for _ in 0..6 {
                            request_animation_frame(|_| {}).await;
                        }
                        let shown = editor_ref
                            .api::<EditorApi>()
                            .map(|api| {
                                let caret = format_caret(&api);
                                let visible = api.visible_range();
                                let in_view = visible.start.line <= 4 && 4 <= visible.end.line;
                                format!("{caret} in-view:{in_view}")
                            })
                            .unwrap_or_else(|| "caret:none in-view:false".to_owned());
                        readback.set(SharedString::from(shown));
                    });
                })
                .child(text(|| "Reload")),
        )
        .child(text(move || readback.get()))
}

#[test]
fn a_reload_keeps_the_caret_line_by_row_and_column() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<ReloadAnchorProbe>()))
        .expect("start the probe");
    app.wait_for("id:anchor-reload").expect("the probe");
    app.press("id:anchor-reload").expect("reload");
    app.wait_for("text:caret:4:1 in-view:true")
        .expect("the caret stays on its line and inside the viewport after the reload");
}

/// A tab under `drafts/`, with a press that reports the removal of the
/// `drafts` directory the way a platform event that names only the
/// directory reports it.
#[component]
fn RemovedDirectoryProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    // The app stores the long spelling; the injected event names the
    // directory the same way its own watch would.
    let drafts = mt_core::workspace::long_path(&directory.path().join("drafts"));
    std::fs::create_dir(&drafts).unwrap();
    let path = drafts.join("plan.md");
    std::fs::write(&path, "# Plan\n").unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let tab = state.tab_untracked(id).expect("the tab");
    let press_state = state.clone();
    let press_drafts = drafts.clone();
    let keep = directory.clone();
    view()
        .test_id("removed-dir-probe")
        .child(
            view()
                .test_id("remove-parent-dir")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    press_state.apply_disk_change(&Change::Removed(press_drafts.clone()));
                })
                .child(text(|| "Remove")),
        )
        .child(text(move || {
            if tab.disk_missing.get() {
                "missing"
            } else {
                "present"
            }
        }))
}

#[test]
fn a_removed_parent_directory_marks_its_open_tabs_missing() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<RemovedDirectoryProbe>()))
        .expect("start the probe");
    app.wait_for("text:present")
        .expect("the tab starts present");
    app.press("id:remove-parent-dir")
        .expect("remove the directory");
    app.wait_for("text:missing")
        .expect("a directory event marks the tab under it missing");
}

/// A long document whose first line carries the version marker.
fn viewport_version(marker: &str) -> String {
    let mut text = format!("{marker} start\n");
    for line in 1..80 {
        text.push_str(&format!("line {line}\n"));
    }
    text
}

/// Scrolls the caret off screen, adopts a new version, and reads the
/// viewport back after the anchor restore's frames.
#[component]
fn ReadingViewportProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("viewport.md");
    std::fs::write(&path, viewport_version("old")).unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(id, editor_ref);
    let tab = state.tab_untracked(id).expect("the tab");
    let readback = signal(SharedString::from("view:?"));
    let press_state = state.clone();
    let press_readback = readback;
    let press_tab = tab.clone();
    let keep = directory.clone();
    view()
        .test_id("viewport-probe")
        .child(mounted_probe_editor(&tab, &editor_ref))
        .child(
            view()
                .test_id("viewport-reload")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.set_selections(vec![EditorSelection::caret(EditorPosition::new(0, 0))]);
                        api.scroll_to_line(60);
                    }
                    std::fs::write(&path, viewport_version("new")).unwrap();
                    let loaded = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, loaded);
                    let readback = press_readback;
                    press_state.spawn_task(async move {
                        for _ in 0..6 {
                            request_animation_frame(|_| {}).await;
                        }
                        let shown = editor_ref
                            .api::<EditorApi>()
                            .map(|api| {
                                let caret = format_caret(&api);
                                let visible = api.visible_range();
                                format!("view:{} {caret}", visible.start.line)
                            })
                            .unwrap_or_else(|| "view:? caret:none".to_owned());
                        readback.set(SharedString::from(shown));
                    });
                })
                .child(text(|| "Reload")),
        )
        .child(text(move || readback.get()))
}

#[test]
fn a_reload_with_the_caret_off_screen_keeps_the_reading_viewport() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<ReadingViewportProbe>()))
        .expect("start the probe");
    app.wait_for("id:viewport-reload").expect("the probe");
    app.press("id:viewport-reload").expect("reload");
    // The caret stays where it was, off screen; the reader's viewport is
    // not pulled back to it.
    wait_for_view_prefix(
        &mut app,
        10,
        "caret:0:0",
        "the viewport keeps its place instead of revealing the caret",
    );
}

/// One logical line long enough to wrap far past the viewport, so the
/// caret at its start and the visible rows are segments of one line.
fn wrapped_line(fill: char) -> String {
    let mut text: String = std::iter::repeat_n(fill, 6_000).collect();
    text.push('\n');
    text
}

/// Scrolls within the wrapped first line so the caret at its start is off
/// screen, adopts a new version, and reads the visible range back after
/// the anchor restore's frames.
#[component]
fn WrappedCaretProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("wrapped.md");
    std::fs::write(&path, wrapped_line('A')).unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(id, editor_ref);
    let tab = state.tab_untracked(id).expect("the tab");
    let readback = signal(SharedString::from("view:?"));
    let press_state = state.clone();
    let press_readback = readback;
    let press_tab = tab.clone();
    let keep = directory.clone();
    view()
        .test_id("wrapped-probe")
        .child(mounted_probe_editor(&tab, &editor_ref))
        .child(
            view()
                .test_id("wrapped-reload")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.set_selections(vec![EditorSelection::caret(EditorPosition::new(0, 0))]);
                        let mut offset = api.scroll_offset();
                        offset.y = px(15.0 * PROBE_LINE);
                        api.set_scroll_offset(offset);
                    }
                    std::fs::write(&path, wrapped_line('B')).unwrap();
                    let loaded = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, loaded);
                    let readback = press_readback;
                    press_state.spawn_task(async move {
                        for _ in 0..6 {
                            request_animation_frame(|_| {}).await;
                        }
                        let shown = editor_ref
                            .api::<EditorApi>()
                            .map(|api| {
                                let caret = format_caret(&api);
                                let visible = api.visible_range();
                                format!("view:{} {caret}", visible.start.column)
                            })
                            .unwrap_or_else(|| "view:? caret:none".to_owned());
                        readback.set(SharedString::from(shown));
                    });
                })
                .child(text(|| "Reload")),
        )
        .child(text(move || readback.get()))
}

#[test]
fn a_reload_with_the_caret_scrolled_past_on_a_wrapped_line_keeps_the_viewport() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<WrappedCaretProbe>()))
        .expect("start the probe");
    app.wait_for("id:wrapped-reload").expect("the probe");
    app.press("id:wrapped-reload").expect("reload");
    // The caret stays at the line's start; the viewport stays on a later
    // wrapped row of the same line instead of revealing the caret.
    wait_for_view_prefix(
        &mut app,
        100,
        "caret:0:0",
        "the wrapped viewport keeps its place instead of revealing the caret",
    );
}

// A caret at `visible_range().end` when a wrapped continuation follows:
// the exclusive end of the last visible row is the first position of the
// off-screen next row. A reload must treat it as off screen and not
// scroll the viewport to it.
#[component]
fn CaretAtVisibleEndProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("boundary.md");
    std::fs::write(&path, wrapped_line('A')).unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(id, editor_ref);
    let tab = state.tab_untracked(id).expect("the tab");
    let readback = signal(SharedString::from("view:?"));
    let press_state = state.clone();
    let press_readback = readback;
    let press_tab = tab.clone();
    let keep = directory.clone();
    view()
        .test_id("boundary-probe")
        .child(mounted_probe_editor(&tab, &editor_ref))
        .child(
            view()
                .test_id("boundary-reload")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    let caret_visible = editor_ref
                        .api::<EditorApi>()
                        .map(|api| {
                            let visible = api.visible_range();
                            api.set_selections(vec![EditorSelection::caret(visible.end)]);
                            let mut offset = api.scroll_offset();
                            offset.y = px(0.0);
                            api.set_scroll_offset(offset);
                            press_state
                                .mounted_editor_anchor(&press_tab)
                                .is_none_or(|anchor| anchor.caret_visible())
                        })
                        .unwrap_or(true);
                    std::fs::write(&path, wrapped_line('B')).unwrap();
                    let loaded = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, loaded);
                    let readback = press_readback;
                    press_state.spawn_task(async move {
                        for _ in 0..6 {
                            request_animation_frame(|_| {}).await;
                        }
                        let shown = editor_ref
                            .api::<EditorApi>()
                            .map(|api| {
                                format!(
                                    "caret-visible:{} view:{}",
                                    caret_visible,
                                    api.visible_range().start.column
                                )
                            })
                            .unwrap_or_else(|| "caret-visible:? view:?".to_owned());
                        readback.set(SharedString::from(shown));
                    });
                })
                .child(text(|| "Reload")),
        )
        .child(text(move || readback.get()))
}

#[test]
fn a_reload_with_the_caret_at_the_exclusive_visible_end_keeps_the_viewport() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<CaretAtVisibleEndProbe>()))
        .expect("start the probe");
    app.wait_for("id:boundary-reload").expect("the probe");
    app.press("id:boundary-reload").expect("reload");
    app.wait_for("text:caret-visible:false view:0")
        .expect("the exclusive visible end is off screen and the viewport stays");
}

/// Lines short enough that the viewport's last visible row ends its line:
/// a caret at `visible_range().end` is the line's visible end, not the
/// first position of a wrapped continuation.
fn short_lines(marker: &str) -> String {
    (0..60)
        .map(|line| format!("{marker} line {line}\n"))
        .collect()
}

// A caret at `visible_range().end` when the last visible row ends its
// line: the caret is visible, so a reload whose rows above push it out of
// the restored viewport must reveal it again.
#[component]
fn LineEndCaretProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("line-end.md");
    std::fs::write(&path, short_lines("A")).unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(id, editor_ref);
    let tab = state.tab_untracked(id).expect("the tab");
    let readback = signal(SharedString::from("caret-visible:?"));
    let press_state = state.clone();
    let press_readback = readback;
    let press_tab = tab.clone();
    let keep = directory.clone();
    let reloaded = format!("{}{}", wrapped_line('B'), short_lines("C"));
    view()
        .test_id("line-end-probe")
        .child(mounted_probe_editor(&tab, &editor_ref))
        .child(
            view()
                .test_id("line-end-reload")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        let end = api.visible_range().end;
                        api.set_selections(vec![EditorSelection::caret(end)]);
                        let mut offset = api.scroll_offset();
                        offset.y = px(0.0);
                        api.set_scroll_offset(offset);
                    }
                    let caret_visible = press_state
                        .mounted_editor_anchor(&press_tab)
                        .is_none_or(|anchor| anchor.caret_visible());
                    std::fs::write(&path, &reloaded).unwrap();
                    let loaded = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, loaded);
                    let readback = press_readback;
                    press_state.spawn_task(async move {
                        for _ in 0..8 {
                            request_animation_frame(|_| {}).await;
                        }
                        let shown = editor_ref
                            .api::<EditorApi>()
                            .map(|api| {
                                let caret = api.selections().last().map(|selection| selection.head);
                                let visible = api.visible_range();
                                let in_view = caret.is_some_and(|caret| {
                                    visible.start <= caret && caret <= visible.end
                                });
                                format!("caret-visible:{caret_visible} in-view:{in_view}")
                            })
                            .unwrap_or_else(|| "caret-visible:? in-view:?".to_owned());
                        readback.set(SharedString::from(shown));
                    });
                })
                .child(text(|| "Reload")),
        )
        .child(text(move || readback.get()))
}

#[test]
fn a_reload_with_the_caret_at_the_last_visible_lines_end_reveals_it() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<LineEndCaretProbe>()))
        .expect("start the probe");
    app.wait_for("id:line-end-reload").expect("the probe");
    app.press("id:line-end-reload").expect("reload");
    app.wait_for("text:caret-visible:true in-view:true")
        .expect("the line-end caret is visible and the reload reveals it");
}

/// Two versions of one document, so the editor's text can tell which
/// adoption a pending caret restore belongs to.
fn superseded_version(marker: &str) -> String {
    (0..40)
        .map(|line| format!("{marker} line {line}\n"))
        .collect()
}

/// Adopts one version with the caret on line 30, then adopts another with
/// the caret on line 0 before the first restore ran, and reads the caret
/// back after the restore frames. The first restore's version is gone by
/// then, so it must not move the caret back to line 30.
#[component]
fn SupersededRestoreProbe() -> impl IntoElement {
    let state = AppState::new();
    let directory = std::rc::Rc::new(tempfile::tempdir().unwrap());
    let path = directory.path().join("superseded.md");
    std::fs::write(&path, superseded_version("old")).unwrap();
    let id = state.add_tab(io::load(&path).unwrap());
    let editor_ref = component_ref::<Editor>();
    state.attach_source_editor(id, editor_ref);
    let tab = state.tab_untracked(id).expect("the tab");
    let readback = signal(SharedString::from("caret:?"));
    let press_state = state.clone();
    let press_readback = readback;
    let press_tab = tab.clone();
    let keep = directory.clone();
    view()
        .test_id("superseded-probe")
        .child(mounted_probe_editor(&tab, &editor_ref))
        .child(
            view()
                .test_id("superseded-reload")
                .on_press(move |_: &PressEvent| {
                    let _ = &keep;
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.set_selections(vec![EditorSelection::caret(EditorPosition::new(
                            30, 1,
                        ))]);
                    }
                    std::fs::write(&path, superseded_version("first")).unwrap();
                    let first = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, first);
                    if let Some(api) = editor_ref.api::<EditorApi>() {
                        api.set_selections(vec![EditorSelection::caret(EditorPosition::new(0, 0))]);
                    }
                    std::fs::write(&path, superseded_version("second")).unwrap();
                    let second = io::load(&path).unwrap();
                    press_state.adopt_disk_version(&press_tab, second);
                    let readback = press_readback;
                    press_state.spawn_task(async move {
                        for _ in 0..8 {
                            request_animation_frame(|_| {}).await;
                        }
                        let shown = editor_ref
                            .api::<EditorApi>()
                            .map(|api| format_caret(&api))
                            .unwrap_or_else(|| "caret:none".to_owned());
                        readback.set(SharedString::from(shown));
                    });
                })
                .child(text(|| "Reload twice")),
        )
        .child(text(move || readback.get()))
}

#[test]
fn a_superseded_reloads_caret_restore_is_skipped() {
    let mut app = Headless::start(EngineConfig::new(Root::of::<SupersededRestoreProbe>()))
        .expect("start the probe");
    app.wait_for("id:superseded-reload").expect("the probe");
    app.press("id:superseded-reload").expect("reload twice");
    app.wait_for("text:caret:0:0")
        .expect("the superseded restore does not move the newer caret");
}
