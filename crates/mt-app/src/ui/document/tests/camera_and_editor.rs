use std::{sync::Arc, time::Duration};

use nsh_core::prelude::*;
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::super::{column, style::punctuation_decorations};
use crate::state::{AppState, Pane};
use crate::test_vault::NoStore;
use crate::ui::{motion, test_support::probe_file, tokens};
use mt_core::credentials::CredentialVault;

fn probe_path() -> std::path::PathBuf {
    probe_file("document", "probe.md", || {
        let mut text = String::from("# Release plan\n\nthe `agent` runs\n");
        for index in 4..59 {
            if index == 4 {
                text.push_str("PRIVATE-CAMERA-SENTINEL\n");
            } else {
                text.push_str(&format!("line {index}\n"));
            }
        }
        text.push_str("END-OF-THE-DOCUMENT\n");
        text
    })
}

fn probe_state() -> AppState {
    let state = AppState::new();
    if let Some(parent) = probe_path().parent() {
        state.open_folder(parent.to_path_buf());
    }
    state.open_file(probe_path());
    state
}

#[component]
fn CameraProbe() -> impl IntoElement {
    let state = probe_state();
    state.review_open.set(true);
    let first_state = state.clone();
    let last_state = state.clone();
    let preview_state = state.clone();
    let source_state = state.clone();
    let close_review_state = state.clone();
    let open_review_state = state.clone();
    view()
        .test_id("probe")
        .flex_col()
        .w(px(760.0))
        .h(px(700.0))
        .text_color(move || tokens::palette().ink)
        .child(
            view()
                .test_id("probe-focus-first")
                .w_full()
                .h(px(8.0))
                .on_press(move || {
                    if let Some(tab) = first_state.active_tab() {
                        first_state.focus_document_line(tab.id, 3);
                    }
                }),
        )
        .child(
            view()
                .test_id("probe-focus-last")
                .w_full()
                .h(px(8.0))
                .on_press(move || {
                    if let Some(tab) = last_state.active_tab() {
                        last_state.focus_document_line(tab.id, 58);
                    }
                }),
        )
        .child(
            view()
                .test_id("probe-pane-preview")
                .w_full()
                .h(px(8.0))
                .on_press(move || {
                    if let Some(tab) = preview_state.active_tab() {
                        preview_state.set_pane(tab.id, Pane::Preview);
                    }
                }),
        )
        .child(
            view()
                .test_id("probe-pane-source")
                .w_full()
                .h(px(8.0))
                .on_press(move || {
                    if let Some(tab) = source_state.active_tab() {
                        source_state.set_pane(tab.id, Pane::Source);
                    }
                }),
        )
        .child(
            view()
                .test_id("probe-review-close")
                .w_full()
                .h(px(8.0))
                .on_press(move || close_review_state.close_review()),
        )
        .child(
            view()
                .test_id("probe-review-open")
                .w_full()
                .h(px(8.0))
                .on_press(move || open_review_state.review_open.set(true)),
        )
        .child(column(state))
}

fn row_and_editor(app: &Headless, line: &str) -> (Bounds<Points>, Bounds<Points>) {
    let nodes = app.screen().layout_nodes();
    let editor = nodes
        .iter()
        .find(|node| node.test_id.as_deref() == Some("source-editor"))
        .expect("the source editor is laid out")
        .bounds;
    let row = nodes
        .iter()
        .find(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.text == line)
        })
        .unwrap_or_else(|| panic!("the row `{line}` is in view"))
        .bounds;
    (row, editor)
}

fn level_offset(app: &Headless, line: &str) -> f32 {
    let (row, editor) = row_and_editor(app, line);
    let row_middle = (row.origin.y.0 + (row.origin.y.0 + row.size.height.0)) / 2.0;
    let editor_middle = (editor.origin.y.0 + (editor.origin.y.0 + editor.size.height.0)) / 2.0;
    row_middle - editor_middle
}

fn glide_probe(reduced: bool) -> Headless {
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<CameraProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::now());
    let mut app = Headless::start(config).expect("start the probe");
    if reduced {
        app.set_environment("reduced motion", |env| env.reduce_motion = true)
            .expect("reduce motion");
    }
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.settle();
    app
}

#[test]
fn punctuation_marks_headings_and_backticks_only() {
    let decorations = punctuation_decorations("# Plan\nthe `agent` runs\nplain\n", &tokens::DARK);
    let ranges: Vec<(u32, u32, u32)> = decorations
        .iter()
        .map(|d| (d.range.start.line, d.range.start.column, d.range.end.column))
        .collect();
    assert!(ranges.contains(&(0, 0, 2)), "{ranges:?}");
    assert!(ranges.contains(&(0, 0, 6)), "{ranges:?}");
    assert!(ranges.contains(&(1, 4, 5)), "{ranges:?}");
    assert!(ranges.contains(&(1, 10, 11)), "{ranges:?}");
    assert_eq!(ranges.len(), 4, "{ranges:?}");
}

#[test]
fn the_camera_levels_an_anchored_line() {
    let mut app = glide_probe(false);
    let glide = Duration::from_millis(motion::CAMERA_MS as u64 + 60);

    let untouched = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        untouched < -100.0,
        "the document moved without a camera request: {untouched} from the centre"
    );

    app.press("id:probe-focus-first").expect("focus line 3");
    app.run_for(glide).expect("the glide");
    let offset = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        offset.abs() <= tokens::TYPE_SOURCE_LINE,
        "line 3 sits {offset} points off the editor's centre"
    );

    app.press("id:probe-focus-last")
        .expect("focus the last line");
    app.run_for(glide).expect("the glide");
    let offset = level_offset(&app, "END-OF-THE-DOCUMENT");
    assert!(
        offset.abs() <= tokens::TYPE_SOURCE_LINE,
        "the last line sits {offset} points off the editor's centre"
    );
}

#[test]
fn the_camera_glides_to_the_anchored_line() {
    let mut app = glide_probe(false);
    let start = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(start < -100.0, "the sentinel starts high: {start}");

    app.press("id:probe-focus-first").expect("focus line 3");
    let pressed = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        (pressed - start).abs() <= tokens::TYPE_SOURCE_LINE,
        "the column jumped at the request: {pressed} from the centre (from {start})"
    );

    app.run_for(Duration::from_millis(60)).expect("mid-glide");
    let mid = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        mid > start + 1.0 && mid < -1.0,
        "mid-glide the line sits at {mid}, not between {start} and the centre"
    );

    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64))
        .expect("the glide ends");
    let end = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        end.abs() <= tokens::TYPE_SOURCE_LINE,
        "after the glide line 3 sits {end} points off the editor's centre"
    );
}

#[test]
fn enabling_reduced_motion_finishes_a_running_camera_glide() {
    let mut app = glide_probe(false);
    app.press("id:probe-focus-first").expect("focus line 3");
    app.run_for(Duration::from_millis(32)).expect("begin glide");
    let mid = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    app.set_environment("reduced motion", |env| env.reduce_motion = true)
        .expect("reduce motion");
    app.run_for(motion::CAMERA_TICK).expect("next camera tick");
    let end = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        mid < -tokens::TYPE_SOURCE_LINE && end.abs() <= tokens::TYPE_SOURCE_LINE,
        "reduced motion must finish the running glide: {mid} -> {end}"
    );
}

#[test]
fn under_reduced_motion_the_camera_cuts() {
    let mut app = glide_probe(true);
    app.press("id:probe-focus-first").expect("focus line 3");
    let offset = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        offset.abs() <= tokens::TYPE_SOURCE_LINE,
        "under reduced motion line 3 sits {offset} points off the centre at once"
    );
}

#[test]
fn a_new_target_mid_glide_retargets_from_where_the_column_is() {
    let mut app = glide_probe(false);
    app.press("id:probe-focus-first").expect("focus line 3");
    app.run_for(Duration::from_millis(60)).expect("mid-glide");
    let (row, _) = row_and_editor(&app, "line 30");
    let before = row.origin.y.0;

    app.press("id:probe-focus-last")
        .expect("focus the last line");
    let (row, _) = row_and_editor(&app, "line 30");
    assert!(
        (row.origin.y.0 - before).abs() <= tokens::TYPE_SOURCE_LINE,
        "the retarget jumped from {before} to {}",
        row.origin.y.0
    );

    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64 + 60))
        .expect("the new glide ends");
    let end = level_offset(&app, "END-OF-THE-DOCUMENT");
    assert!(
        end.abs() <= tokens::TYPE_SOURCE_LINE,
        "after the retarget the last line sits {end} points off the centre"
    );
}

#[test]
fn a_view_cycle_keeps_the_editor_and_held_line() {
    let mut app = glide_probe(false);
    app.press("id:probe-focus-first").expect("focus line 3");
    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64 + 60))
        .expect("the glide ends");

    let editor_id = |app: &Headless| {
        app.screen()
            .layout_nodes()
            .iter()
            .find(|node| node.test_id.as_deref() == Some("source-editor"))
            .expect("the source editor stays mounted")
            .id
    };
    let editor = editor_id(&app);
    app.press("id:probe-pane-preview").expect("to Preview");
    assert_eq!(editor_id(&app), editor);
    app.press("id:probe-pane-source").expect("back to Source");
    assert_eq!(editor_id(&app), editor);
    let offset = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        offset.abs() <= tokens::TYPE_SOURCE_LINE,
        "back in Source line 3 sits {offset} points off the centre with no time passing"
    );
}

#[test]
fn reopening_review_does_not_replay_the_last_camera_request() {
    let mut app = glide_probe(false);
    app.press("id:probe-focus-last")
        .expect("the result has an anchor near the end");
    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64 + 60))
        .expect("the result's camera glide ends");
    let anchored = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");

    app.press("id:probe-review-close").expect("close Review");
    app.scroll("id:source-editor", px(-500.0))
        .expect("scroll elsewhere");
    app.wait(Duration::from_millis(20))
        .expect("the scroll lands");
    let scrolled = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        (scrolled - anchored).abs() > 2.0 * tokens::TYPE_SOURCE_LINE,
        "the test scroll must leave the result anchor: {anchored} -> {scrolled}"
    );

    app.press("id:probe-review-open")
        .expect("prepare another Review without a result yet");
    app.run_for(Duration::from_millis(60))
        .expect("a frame before another result arrives");
    let reopened = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        (reopened - scrolled).abs() <= 1.0,
        "Review replayed the previous anchor before a new result: {scrolled} -> {reopened}"
    );
}

#[test]
fn the_users_typing_ends_the_glide() {
    let mut app = glide_probe(false);
    app.press("id:probe-focus-first").expect("focus line 3");
    app.run_for(Duration::from_millis(20))
        .expect("early in the glide");
    app.type_text("id:source-editor", "x")
        .expect("the user types");
    let typed = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64))
        .expect("the glide's time passes");
    let after = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        (after - typed).abs() < 1.0,
        "the camera kept moving after the user typed: {typed} -> {after}"
    );
    assert!(
        after < -tokens::TYPE_SOURCE_LINE,
        "the camera finished its glide over the user's typing: {after} from the centre"
    );
}

#[test]
fn the_users_scroll_ends_the_glide() {
    let mut app = glide_probe(false);
    app.press("id:probe-focus-first").expect("focus line 3");
    app.run_for(Duration::from_millis(20))
        .expect("early in the glide");
    app.scroll("id:source-editor", px(-10.0))
        .expect("the user scrolls back");
    let scrolled = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    app.run_for(Duration::from_millis(motion::CAMERA_MS as u64))
        .expect("the glide's time passes");
    let after = level_offset(&app, "PRIVATE-CAMERA-SENTINEL");
    assert!(
        (after - scrolled).abs() < 1.0,
        "the camera kept moving after the user scrolled: {scrolled} -> {after}"
    );
    assert!(
        after < -tokens::TYPE_SOURCE_LINE,
        "the camera finished its glide over the user's scroll: {after} from the centre"
    );
}

#[test]
fn the_source_is_set_in_the_specs_ink() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<CameraProbe>(),
    ))
    .expect("start the probe");
    app.wait_for("label:Markdown source")
        .expect("source editor");
    app.settle();

    let body = app
        .screen()
        .span_style("text:line 20")
        .expect("a body line's style");
    assert_eq!(body.font_size.0, tokens::TYPE_SOURCE);
    assert_eq!(body.line_height.0, tokens::TYPE_SOURCE_LINE);
    let family = body
        .font_family
        .as_ref()
        .map(|family| family.name().to_string())
        .unwrap_or_default();
    assert!(
        family.contains("Martian Mono"),
        "the source is set in {family:?}"
    );
    let ink = [tokens::DARK.ink, tokens::LIGHT.ink];
    assert!(
        ink.contains(&body.color),
        "the source body is {:?}, not the room's ink",
        body.color
    );

    let marker = app
        .screen()
        .span_style("text:# ")
        .expect("the heading's marker");
    let punctuation = [tokens::DARK.ink_at(0.34), tokens::LIGHT.ink_at(0.34)];
    assert!(
        punctuation.contains(&marker.color),
        "the punctuation is {:?}, not 34% ink",
        marker.color
    );

    let heading = app
        .screen()
        .span_style("text:Release plan")
        .expect("the heading's words");
    let stepped = [tokens::DARK.ink_at(0.92), tokens::LIGHT.ink_at(0.92)];
    assert!(
        stepped.contains(&heading.color),
        "the heading's words are {:?}, not 92% ink",
        heading.color
    );
}

#[component]
fn LateEditorFocusProbe() -> impl IntoElement {
    let state = AppState::with_vault(CredentialVault::with_test_store(Arc::new(NoStore)));
    // new_document requests focus before its source view can mount.
    state.new_document();
    let mounted = signal(false);
    view()
        .flex_col()
        .w(px(500.0))
        .h(px(400.0))
        .child(
            view()
                .test_id("mount-late-editor")
                .h(px(40.0))
                .w_full()
                .focusable(false)
                .on_press(move || mounted.set(true)),
        )
        .child(when(move || mounted.get(), move || column(state.clone())))
}

#[test]
fn a_source_editor_that_mounts_after_the_retry_budget_takes_requested_focus() {
    let mut config =
        nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<LateEditorFocusProbe>());
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config.environment.os = nsh_core::platform::Os::Windows;
    let mut app = nsh_testing::Headless::start(config).expect("start the late-mount probe");
    app.wait_for("id:mount-late-editor")
        .expect("the editor is still gated");
    app.run_for(Duration::from_millis(
        32 * (u64::from(AppState::FOCUS_RETRY_FRAMES) + 2),
    ))
    .expect("let the frame retries expire before the mount");
    assert!(!app.screen().matches("id:source-editor").unwrap());

    app.press("id:mount-late-editor")
        .expect("release the mount, without focusing a control");
    let editor = "label:Markdown source";
    app.wait_for(editor).expect("the editor is mounted");
    app.press_key("x")
        .expect("type without clicking the editor");
    assert_eq!(
        app.screen()
            .input_text(editor)
            .expect("read the mounted editor"),
        Some("x"),
        "the late mount must take the keyboard after frame retries expire"
    );
}
