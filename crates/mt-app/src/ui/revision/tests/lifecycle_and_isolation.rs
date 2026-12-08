use std::time::Duration;

use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::super::{copy::S, *};
use super::{
    OTHER_CHANGES, OTHER_TEXT, PROBE_TEXT, REPLACEMENT_CHANGES, TWO_CHANGES, manual_config,
    open_probe_document, present,
};

#[component]
fn OtherDocumentProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    let first = state.active.get().expect("the first tab");
    present(&state, PROBE_TEXT, TWO_CHANGES);
    open_probe_document(&state, PROBE_TEXT);
    let other_empty = signal(state.revision_hunks.get_untracked().is_empty());
    state.set_active(first);
    let live_again = signal(!state.revision_hunks.get_untracked().is_empty());
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(
            text(move || {
                format!(
                    "other empty: {} live again: {}",
                    other_empty.get(),
                    live_again.get()
                )
            })
            .test_id("revision-other-doc-state"),
        )
        .child(field(state, Language::English))
}

#[test]
fn a_proposal_stays_with_its_own_document() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        OtherDocumentProbe,
    >()))
    .expect("start the field");
    app.wait_for("text:other empty: true live again: true")
        .expect("the proposal left the tab it does not belong to");
    app.wait_for("id:revision-accept")
        .expect("returning shows the proposal again");
    assert!(
        !app.shows(&S::OtherDocument.text(Language::English)),
        "no cross-document proposal ever shows"
    );
    assert!(
        !app.shows("Stale — edited after review"),
        "nothing was edited after the review"
    );
    app.press("id:revision-accept")
        .expect("the proposal accepts on its own document");
}

#[component]
fn CrossTabDecisionsProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    let a = state.active.get().expect("A");
    open_probe_document(&state, OTHER_TEXT);
    present(&state, OTHER_TEXT, OTHER_CHANGES);
    state.finish_revision(2);
    let b = state.active.get().expect("B");
    state.set_active(a);
    let open_b = state.clone();
    let open_a = state.clone();
    let field_state = state.clone();
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(
            view()
                .test_id("probe-open-b")
                .focusable(false)
                .on_press(move |_: &PressEvent| open_b.set_active(b))
                .child(prims::rest("Open B")),
        )
        .child(
            view()
                .test_id("probe-open-a")
                .focusable(false)
                .on_press(move |_: &PressEvent| open_a.set_active(a))
                .child(prims::rest("Open A")),
        )
        .child(field(field_state, Language::English))
}

#[test]
fn decisions_stay_with_the_tab_that_made_them() {
    let mut app =
        Headless::start(manual_config::<CrossTabDecisionsProbe>()).expect("start the probe");
    app.wait_for("id:revision-field").expect("the field");
    app.wait_for("text:0 of 2 decided").expect("A's hunks");
    app.press_key("a").expect("accept the docked hunk on A");
    app.wait_for("text:1 of 2 decided").expect("A decided one");
    app.next_frame(Duration::from_millis(150))
        .expect("the advance settles");

    app.press("id:probe-open-b").expect("B");
    app.wait_for("text:No changes were approved — the document is unchanged.")
        .expect("B's finished revision is shown");
    app.press("id:probe-open-a").expect("back to A");
    app.wait_for("text:1 of 2 decided")
        .expect("A's decision survived B");
    app.press_key("ctrl+z").expect("undo on A");
    app.wait_for("text:0 of 2 decided")
        .expect("Undo took A's decision back");
}

#[component]
fn BusyEscapeProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    let tab = state.active_tab().expect("the tab");
    state.arm_request_for_test(crate::state::RequestKind::Revision, tab.id);
    let open_state = state.clone();
    view()
        .child(when(
            move || open_state.revision_field_open(),
            move || field(state.clone(), Language::English),
        ))
        .child(text("probe-tail"))
}

#[test]
fn escape_cancels_a_busy_revision_and_its_row_shows_the_hint() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        BusyEscapeProbe,
    >()))
    .expect("start");
    app.wait_for("id:revision-busy").expect("the busy row");
    assert!(app.shows("Esc"), "the busy row carries the Esc hint");
    app.press_key("escape").expect("press Esc");
    app.wait_for_gone("id:revision-field", Duration::from_secs(2))
        .expect("the cancelled revision left the field");
    app.wait_for("text:probe-tail").expect("the probe's tail");
}

#[component]
fn RevisionBusyProjectionProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    let first = state.active.get().expect("A");
    open_probe_document(&state, PROBE_TEXT);
    let second = state.active.get().expect("B");
    state.set_active(first);
    state.arm_request_for_test(crate::state::RequestKind::Revision, first);
    let open_b = state.clone();
    let open_a = state.clone();
    let open_state = state.clone();
    view()
        .flex_col()
        .w(px(760.0))
        .h(px(720.0))
        .child(
            view()
                .test_id("probe-open-b")
                .focusable(false)
                .on_press(move |_: &PressEvent| open_b.set_active(second))
                .child(prims::rest("Open B")),
        )
        .child(
            view()
                .test_id("probe-open-a")
                .focusable(false)
                .on_press(move |_: &PressEvent| open_a.set_active(first))
                .child(prims::rest("Open A")),
        )
        .child(when(
            move || open_state.revision_field_open(),
            move || field(state.clone(), Language::English),
        ))
}

#[test]
fn a_busy_revision_shows_only_on_the_tab_that_owns_it() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        RevisionBusyProjectionProbe,
    >()))
    .expect("start the probe");
    app.wait_for("id:revision-busy").expect("A's busy row");
    app.press("id:probe-open-b").expect("switch to B");
    app.wait_for_gone("id:revision-busy", Duration::from_secs(2))
        .expect("B never shows A's busy row");
    app.press_key("escape").expect("Esc on the idle tab");
    app.press("id:probe-open-a").expect("back to A");
    app.wait_for("id:revision-busy")
        .expect("A's row is back, its request untouched by B's Esc");
    app.press_key("escape").expect("Esc on the owning tab");
    app.wait_for_gone("id:revision-busy", Duration::from_secs(2))
        .expect("the owning tab's Esc cancels its own row");
}

#[component]
fn OutcomeProbe() -> impl IntoElement {
    let state = AppState::new();
    state.revision_status.set(Some(failure_text()));
    let show_state = state.clone();
    let fail_state = state.clone();
    view()
        .child(when(
            move || show_state.revision_field_open(),
            move || field(state.clone(), Language::English),
        ))
        .child(
            text("fail-again")
                .on_press(move || fail_state.revision_status.set(Some(failure_text()))),
        )
        .child(text("probe-tail"))
}

fn failure_text() -> SharedString {
    SharedString::from("Revision failed: Timed out after 60 s")
}

#[component]
fn SwapProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    let swap_state = state.clone();
    view()
        .child(text("swap").on_press(move || {
            let current = swap_state
                .active_tab()
                .expect("the probe document")
                .text
                .get()
                .to_string();
            present(&swap_state, &current, REPLACEMENT_CHANGES);
        }))
        .child(field(state, Language::English))
}

#[component]
fn DismissFocusProbe() -> impl IntoElement {
    let state = AppState::new();
    open_probe_document(&state, PROBE_TEXT);
    present(&state, PROBE_TEXT, TWO_CHANGES);
    let text_state = state.clone();
    view()
        .flex_col()
        .h(relative(1.0))
        .child(
            text(move || {
                if text_state
                    .active_tab()
                    .is_some_and(|tab| tab.text.get().contains('q'))
                {
                    "typed"
                } else {
                    "untouched"
                }
            })
            .test_id("dismiss-editor-state"),
        )
        .child(crate::ui::shell(
            state,
            Language::English,
            crate::ui::tokens::Layout::Wide,
        ))
}

#[test]
fn dismissing_done_returns_keyboard_focus_to_the_editor() {
    let mut app = Headless::start(manual_config::<DismissFocusProbe>()).expect("start the shell");
    app.set_viewport(Size {
        width: Points(1440.0),
        height: Points(900.0),
    })
    .expect("a 1440x900 window");
    app.first_render().expect("first render");
    app.wait_for("id:revision-accept")
        .expect("the first hunk is on screen");

    app.press("id:revision-accept")
        .expect("accept the first hunk");
    app.wait_for("text:1 of 2 decided")
        .expect("the first decision");
    app.next_frame(Duration::from_millis(
        crate::ui::motion::EXTINGUISH_MS as u64 + 20,
    ))
    .expect("the next hunk docks");
    app.press("id:revision-accept")
        .expect("accept the second hunk");
    app.wait_for("text:2 of 2 decided")
        .expect("both hunk decisions");
    app.press("id:revision-done").expect("finish the proposal");
    app.wait_for("id:revision-dismiss")
        .expect("the Done outcome has a dismiss action");
    app.press("id:revision-dismiss")
        .expect("dismiss the outcome");

    app.press_key("q").expect("type into the focused editor");
    app.wait_for("text:typed")
        .expect("the source buffer receives the character");
}

#[test]
fn a_dismissed_outcome_never_hides_the_next_one() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<OutcomeProbe>(),
    ))
    .expect("start");
    app.wait_for("text:Revision failed: Timed out after 60 s")
        .expect("the failure is on screen");
    app.wait_for("id:revision-dismiss").expect("a way out");
    app.press("id:revision-dismiss").expect("dismiss");
    app.wait_for("text:probe-tail").expect("the probe's tail");
    assert!(
        !app.shows("Revision failed: Timed out after 60 s"),
        "the dismissed outcome hides the field"
    );

    app.press("text:fail-again").expect("it fails the same way");
    app.wait_for("text:Revision failed: Timed out after 60 s")
        .expect("the same failure shows again");
    assert!(
        app.screen()
            .matches("id:revision-dismiss")
            .expect("the selector"),
        "and can be dismissed again: {:?}",
        app.screen().texts()
    );
}

#[test]
fn done_key_stays_unbound_where_nothing_applies() {
    let mut app = Headless::start(EngineConfig::new(
        nsh_testing::windowed_root::<OutcomeProbe>(),
    ))
    .expect("start");
    app.wait_for("text:Revision failed: Timed out after 60 s")
        .expect("the failure is on screen");
    app.press_key("ctrl+enter").expect("press Ctrl+Enter");
    app.wait_for("text:probe-tail").expect("the probe's tail");
    assert!(
        app.shows("Revision failed: Timed out after 60 s"),
        "the outcome is untouched: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.shows(crate::state::flow_copy::S::RevisionUnavailable.text(Language::English)),
        "and `Done` did not claim the key: {:?}",
        app.screen().texts()
    );
}

#[test]
fn a_second_proposal_starts_the_decisions_over() {
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<SwapProbe>()))
        .expect("start the field");
    app.wait_for("id:revision-field").expect("the field");
    app.press_key("a").expect("press A");
    app.wait_for("text:1 of 2 decided").expect("one decided");
    app.wait_for("text:Tighten the promise. · Accepted")
        .expect("the accepted hunk's row");

    app.press("text:swap").expect("a second proposal");
    app.wait_for("text:0 of 2 decided")
        .expect("the decisions started over");
    assert!(
        app.shows("compiles cleanly") && app.shows("Another take."),
        "the second proposal's docked hunk: {:?}",
        app.screen().texts()
    );
    assert!(
        !app.shows("· Accepted") && !app.shows("· Rejected"),
        "nothing is shown as decided: {:?}",
        app.screen().texts()
    );
    assert!(
        app.screen()
            .matches("id:revision-accept")
            .expect("the selector"),
        "and its hunk can be accepted: {:?}",
        app.screen().texts()
    );
}

static CONFLICT_DOCUMENT: std::sync::Mutex<Option<std::path::PathBuf>> =
    std::sync::Mutex::new(None);
const CONFLICT_SOURCE: &str = "Original\nUnchanged\n";

#[component]
fn SaveConflictProbe() -> impl IntoElement {
    let path = CONFLICT_DOCUMENT
        .lock()
        .expect("the document path")
        .clone()
        .expect("the test set the document path");
    let state = AppState::with_vault(mt_core::credentials::CredentialVault::with_test_store(
        std::sync::Arc::new(crate::test_vault::NoStore),
    ));
    state.open_file(path);
    let propose_state = state.clone();
    let save_state = state.clone();
    let conflict_state = state.clone();
    let banner_state = state.clone();
    let tabs = state.tabs;
    view()
        .child(text("propose").on_press(move || {
            present(
                &propose_state,
                CONFLICT_SOURCE,
                &[("Revise the word.", "Original", "Revised")],
            );
        }))
        .child(text("save").on_press(move || save_state.save_active()))
        .child(when(
            move || crate::ui::notices::has_conflict(&conflict_state),
            move || {
                crate::ui::notices::conflict_banner(banner_state.clone(), Language::English, |_| {})
            },
        ))
        .child(text(move || {
            let tabs = tabs.get();
            let tab = tabs.first();
            format!(
                "Buffer: {:?} dirty={}",
                tab.map(|tab| tab.text.get().to_string())
                    .unwrap_or_default(),
                tab.is_some_and(|tab| tab.dirty.get())
            )
        }))
        .child(field(state, Language::English))
}

#[test]
fn an_applied_change_does_not_overwrite_a_file_changed_on_disk() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("plan.md");
    std::fs::write(&path, CONFLICT_SOURCE).expect("the file on disk");
    *CONFLICT_DOCUMENT.lock().expect("the document path") = Some(path.clone());

    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<
        SaveConflictProbe,
    >()))
    .expect("start the probe");
    let opened = format!("Buffer: {CONFLICT_SOURCE:?} dirty=false");
    app.wait_for(&format!("text:{opened}"))
        .expect("the file is open");
    app.press("text:propose").expect("present the proposal");
    app.wait_for("id:revision-field").expect("the field");
    app.press_key("a").expect("accept the hunk");
    let applied = format!("Buffer: {:?} dirty=true", "Revised\nUnchanged\n");
    app.wait_for(&format!("text:{applied}"))
        .expect("the accepted hunk is in the buffer");
    app.press_key("ctrl+enter").expect("press Ctrl+Enter");
    app.wait_for("text:/^Approved changes applied to the document/")
        .expect("Done ran");
    assert_eq!(
        app.screen()
            .count("id:conflict-banner")
            .expect("the selector"),
        0,
        "no conflict before the other writer"
    );

    let external = "Changed elsewhere, at another length.\n";
    std::fs::write(&path, external).expect("the other writer's change");
    app.press("text:save").expect("save");
    app.wait_for("id:conflict-banner")
        .expect("the save is refused as a conflict");
    assert_eq!(
        std::fs::read_to_string(&path).expect("read the file"),
        external,
        "a refused save leaves the disk alone"
    );
    assert!(
        app.shows(&applied),
        "the accepted text stays, unsaved: {:?}",
        app.screen().texts()
    );
}
