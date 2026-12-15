//! Goal 27's headless editing proofs: the per-tab undo history across tab,
//! view and Settings switches, the save mark's dirty rules, Revision
//! precedence, coalesced preview rebuilds on the large fixture, a superseded
//! parse never landing, and the reading surface's hand-off into editing.

use std::time::Duration;

use nsh_core::Points;

use super::*;
use crate::state::{Pane, Ticket};

/// The fixtures: two plain documents and the 10,000-line performance
/// fixture, all in a temporary directory except the committed large one so
/// parallel tests never share bytes.
struct EditingFixture {
    directory: tempfile::TempDir,
    alpha: std::path::PathBuf,
    bravo: std::path::PathBuf,
    large: std::path::PathBuf,
    save_as: std::path::PathBuf,
}

impl EditingFixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("an editing fixture directory");
        let alpha = directory.path().join("alpha.md");
        let mut text = String::from("alpha line\n");
        for index in 1..300 {
            text.push_str(&format!("alpha row {index}\n"));
        }
        std::fs::write(&alpha, text).expect("alpha fixture");
        let bravo = directory.path().join("bravo.md");
        std::fs::write(&bravo, "bravo line\n").expect("bravo fixture");
        let large = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/perf/large-10k.md");
        let save_as = directory.path().join("saved.md");
        Self {
            directory,
            alpha,
            bravo,
            large,
            save_as,
        }
    }
}

#[component]
fn EditingProbe() -> impl IntoElement {
    let fixture = EditingFixture::new();
    let state = AppState::new();
    state.open_folder(fixture.directory.path().to_path_buf());
    state.open_file(fixture.alpha.clone());
    state.open_file(fixture.bravo.clone());
    let fixture = std::rc::Rc::new(fixture);
    let hold = fixture.clone();
    let alpha = fixture.clone();
    let bravo = fixture.clone();
    let large = fixture.clone();
    let save_as = fixture.clone();
    let captured: Signal<Option<Ticket>> = signal(None);
    let stale = signal(SharedString::from("stale: none"));
    let dirty_state = state.clone();
    let view_state = state.clone();
    let fullscreen_state = state.clone();
    let rebuilds_state = state.clone();
    let line_state = state.clone();
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(focus_trace_text(&state))
        .child(
            text(move || {
                let dirty = dirty_state.active_tab().is_some_and(|tab| tab.dirty.get());
                SharedString::from(format!("dirty {dirty}"))
            })
            .test_id("probe-dirty"),
        )
        .child(
            text(move || SharedString::from(format!("view {:?}", view_state.active_view())))
                .test_id("probe-view"),
        )
        .child(
            text(move || {
                SharedString::from(format!(
                    "fullscreen {}",
                    fullscreen_state.fullscreen_reading.get()
                ))
            })
            .test_id("probe-fullscreen"),
        )
        .child(
            text(move || {
                let rebuilds = rebuilds_state
                    .active_tab()
                    .map_or(0, |tab| tab.preview_rebuilds.get());
                SharedString::from(format!("rebuilds {rebuilds}"))
            })
            .test_id("probe-rebuilds"),
        )
        .child(text(move || stale.get()).test_id("probe-stale"))
        .child(
            text(move || SharedString::from(format!("target {}", save_as.save_as.display())))
                .test_id("probe-save-as-path"),
        )
        .child(
            text(move || {
                let focus = line_state.document_focus.get();
                SharedString::from(format!(
                    "line {} reading {}",
                    focus.line, focus.from_reading
                ))
            })
            .test_id("probe-focus-line"),
        )
        .child(
            view()
                .flex_row()
                .child(control("probe-hold", &state, move |_| {
                    let _ =
                        std::fs::metadata(hold.directory.path()).expect("the fixture stays alive");
                }))
                .child(control("probe-tab-alpha", &state, {
                    let alpha = alpha.clone();
                    move |state| {
                        state.open_file(alpha.alpha.clone());
                        state.focus_editor();
                    }
                }))
                .child(control("probe-tab-bravo", &state, {
                    let bravo = bravo.clone();
                    move |state| {
                        state.open_file(bravo.bravo.clone());
                        state.focus_editor();
                    }
                }))
                .child(control("probe-tab-large", &state, {
                    let large = large.clone();
                    move |state| {
                        state.open_file(large.large.clone());
                        state.focus_editor();
                    }
                }))
                .child(control("probe-source", &state, |state| {
                    pane(state, Pane::Source)
                }))
                .child(control("probe-split", &state, |state| {
                    pane(state, Pane::Split)
                }))
                .child(control("probe-preview", &state, |state| {
                    pane(state, Pane::Preview)
                }))
                .child(control("probe-save", &state, |state| state.save_active()))
                .child(control("probe-save-as", &state, |state| {
                    state.save_as_active()
                }))
                .child(control("probe-focus", &state, |state| state.focus_editor()))
                .child(control("probe-settings-open", &state, |state| {
                    state.settings_open.set(true)
                }))
                .child(control("probe-settings-close", &state, |state| {
                    state.settings_open.set(false);
                    state.focus_editor();
                }))
                .child(control("probe-fullscreen-enter", &state, |state| {
                    state.enter_fullscreen_reading()
                }))
                .child(control("probe-capture-ticket", &state, move |state| {
                    captured.set(state.active_tab().map(|tab| tab.preview_ticket()));
                }))
                .child(control("probe-stale-commit", &state, move |state| {
                    let Some(ticket) = captured.get_untracked() else {
                        return;
                    };
                    let Some(tab) = state.active_tab() else {
                        return;
                    };
                    let landed = crate::ui::preview::commit_preview_for_test(&tab, ticket, "<old");
                    stale.set(SharedString::from(format!("stale {landed}")));
                }))
                .child(control("probe-keep", &state, |_| {})),
        )
        .child({
            let presence = notices::StatusPresence::new(state.clone());
            shell_root(state.clone(), presence)
        })
}

fn editing_app() -> Headless {
    let mut config =
        EngineConfig::new(nsh_testing::windowed_root::<EditingProbe>().tokens(tokens::theme()));
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the editing probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the editing window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    press(&mut app, "probe-tab-alpha");
    app
}

fn probe_text(app: &Headless, id: &str) -> String {
    node(app, id)
        .text
        .map_or_else(String::new, |text| text.text.text.to_string())
}

/// Waits until the editor lays out `want` as one row's whole text.
fn wait_for_editor(app: &mut Headless, want: &str) {
    let shown = app.wait_until(
        &format!("the editor to show {want:?}"),
        Duration::from_secs(5),
        |screen| {
            screen.layout_nodes().iter().any(|node| {
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.text == want)
            })
        },
    );
    if shown.is_err() {
        panic!(
            "the editor never showed {want:?}: {:?}",
            app.screen().texts()
        );
    }
}

/// Waits until a probe's own text reads `want`.
fn wait_for_probe(app: &mut Headless, id: &str, want: &str) {
    let shown = app.wait_until(
        &format!("`{id}` to read {want:?}"),
        Duration::from_secs(5),
        |screen| {
            screen.layout_nodes().iter().any(|node| {
                node.test_id.as_deref() == Some(id)
                    && node
                        .text
                        .as_ref()
                        .is_some_and(|text| text.text.text == want)
            })
        },
    );
    if shown.is_err() {
        panic!("`{id}` never read {want:?}: {:?}", app.screen().texts());
    }
}

fn dirty_mark(app: &Headless) -> bool {
    app.screen()
        .matches("id:title-dirty")
        .expect("the title row is readable")
}

#[test]
fn per_tab_undo_and_redo_survive_tab_switches() {
    let mut app = editing_app();
    press(&mut app, "probe-tab-bravo");
    app.type_text("id:source-editor", "B1")
        .expect("type into bravo");
    wait_for_editor(&mut app, "B1bravo line");
    press(&mut app, "probe-tab-alpha");
    app.type_text("id:source-editor", "A1")
        .expect("type into alpha");
    wait_for_editor(&mut app, "A1alpha line");

    press(&mut app, "probe-tab-bravo");
    app.press_key("mod+z").expect("undo bravo's edit");
    wait_for_editor(&mut app, "bravo line");
    app.press_key("shift+mod+z").expect("redo bravo's edit");
    wait_for_editor(&mut app, "B1bravo line");

    press(&mut app, "probe-tab-alpha");
    app.press_key("mod+z").expect("undo alpha's edit");
    wait_for_editor(&mut app, "alpha line");
    app.press_key("mod+y").expect("redo alpha's edit");
    wait_for_editor(&mut app, "A1alpha line");
}

#[test]
fn undo_survives_view_tracks_fullscreen_and_settings() {
    let mut app = editing_app();
    app.type_text("id:source-editor", "K")
        .expect("type before the track changes");
    wait_for_editor(&mut app, "Kalpha line");
    press(&mut app, "probe-preview");
    app.wait_for("id:preview-text").expect("the preview");
    press(&mut app, "probe-source");
    app.press_key("mod+z").expect("undo across the tracks");
    wait_for_editor(&mut app, "alpha line");

    app.type_text("id:source-editor", "M")
        .expect("type before reading");
    wait_for_editor(&mut app, "Malpha line");
    press(&mut app, "probe-fullscreen-enter");
    app.wait_for("id:reading-exit").expect("the reading chrome");
    press(&mut app, "reading-exit");
    app.wait_for_gone("id:reading-exit", Duration::from_secs(5))
        .expect("reading closes");
    app.press_key("mod+z").expect("undo after reading");
    wait_for_editor(&mut app, "alpha line");

    app.type_text("id:source-editor", "N")
        .expect("type before Settings");
    wait_for_editor(&mut app, "Nalpha line");
    press(&mut app, "probe-settings-open");
    app.wait_for("id:settings-page").expect("the Settings page");
    press(&mut app, "probe-settings-close");
    app.wait_for_gone("id:settings-page", Duration::from_secs(5))
        .expect("the Settings page closes");
    app.press_key("mod+z").expect("undo across Settings");
    wait_for_editor(&mut app, "alpha line");
}

#[test]
fn undo_back_to_the_saved_text_clears_dirty_and_past_it_keeps_it() {
    let mut app = editing_app();
    app.type_text("id:source-editor", "S")
        .expect("type before the save");
    wait_for_editor(&mut app, "Salpha line");
    assert!(dirty_mark(&app), "an unsaved edit marks the title");

    press(&mut app, "probe-save");
    assert_eq!(probe_text(&app, "probe-dirty"), "dirty false");
    assert!(!dirty_mark(&app), "the save clears the mark");

    app.type_text("id:source-editor", "T")
        .expect("type after the save");
    wait_for_editor(&mut app, "STalpha line");
    assert!(dirty_mark(&app));
    app.press_key("mod+z").expect("undo back to the save");
    wait_for_editor(&mut app, "Salpha line");
    assert!(
        !dirty_mark(&app),
        "undoing to the saved text clears the dirty mark"
    );
    app.press_key("mod+z").expect("undo past the save");
    wait_for_editor(&mut app, "alpha line");
    assert!(
        dirty_mark(&app),
        "undoing past the save leaves the buffer unlike disk"
    );
}

#[test]
fn save_as_writes_the_new_target_and_starts_a_clean_history() {
    // The picker gate is a process-global the picker tests set under this
    // lock: hold it so this Save As never waits on their gate.
    let _serial = crate::test_env::lock();
    let mut app = editing_app();
    let target = std::path::PathBuf::from(
        probe_text(&app, "probe-save-as-path")
            .strip_prefix("target ")
            .expect("the save-as target readout")
            .to_owned(),
    );
    app.type_text("id:source-editor", "W")
        .expect("type before Save As");
    wait_for_editor(&mut app, "Walpha line");
    assert!(dirty_mark(&app));

    app.on_pick_save_path(Some(target.clone()))
        .expect("answer the Save As picker");
    press(&mut app, "probe-save-as");
    wait_for_probe(&mut app, "title-file-name", "saved.md");
    let written = std::fs::read_to_string(&target).expect("the new target");
    assert!(
        written.starts_with("Walpha line\n") && written.ends_with("alpha row 299\n"),
        "the new target holds the edited document"
    );
    assert_eq!(probe_text(&app, "probe-dirty"), "dirty false");
    assert!(!dirty_mark(&app), "Save As clears the dirty mark");

    press(&mut app, "probe-focus");
    app.press_key("mod+z").expect("undo after Save As");
    assert_eq!(
        probe_text(&app, "probe-dirty"),
        "dirty false",
        "the rebound tab starts with no history to undo"
    );
    wait_for_editor(&mut app, "Walpha line");
}

#[test]
fn a_burst_of_edits_rebuilds_the_preview_once_and_a_late_parse_is_dropped() {
    let mut app = editing_app();
    press(&mut app, "probe-tab-large");
    app.wait_for("label:Markdown source")
        .expect("the large document");
    app.pause_clock().expect("the fixture's clock can pause");
    press(&mut app, "probe-split");
    wait_for_probe(&mut app, "probe-rebuilds", "rebuilds 1");
    press(&mut app, "probe-capture-ticket");

    for _ in 0..20 {
        app.type_text("id:source-editor", "z")
            .expect("a keystroke in the burst");
    }
    assert_eq!(
        probe_text(&app, "probe-rebuilds"),
        "rebuilds 1",
        "the burst scheduled no extra build before the debounce window"
    );
    app.run_for(Duration::from_millis(
        crate::ui::motion::PREVIEW_REBUILD_MS + 20,
    ))
    .expect("the debounce window fires");
    wait_for_probe(&mut app, "probe-rebuilds", "rebuilds 2");
    app.wait_for("id:preview-text >> text:/zzzzzzzz/")
        .expect("the preview shows the burst");
    app.run_for(Duration::from_millis(200))
        .expect("the settled window");
    assert_eq!(
        probe_text(&app, "probe-rebuilds"),
        "rebuilds 2",
        "a settled burst schedules no further build"
    );

    press(&mut app, "probe-stale-commit");
    assert_eq!(
        probe_text(&app, "probe-stale"),
        "stale false",
        "the older ticket is dropped"
    );
    assert_eq!(
        probe_text(&app, "probe-rebuilds"),
        "rebuilds 2",
        "a stale answer never counts as a rebuild"
    );
    app.wait_for("id:preview-text >> text:/zzzzzzzz/")
        .expect("the newer preview stays");
}

#[test]
fn reading_hands_the_source_editor_the_readers_place() {
    let mut app = editing_app();
    press(&mut app, "probe-preview");
    app.wait_for("id:preview-text").expect("the full preview");
    app.scroll("id:preview-text", px(700.0))
        .expect("scroll the reading");
    press(&mut app, "title-view");
    assert_eq!(probe_text(&app, "probe-view"), "view Edit");
    let place: u32 = probe_text(&app, "probe-focus-line")
        .split(' ')
        .nth(1)
        .and_then(|line| line.parse().ok())
        .expect("the hand-off line");
    assert!(place > 0, "the reader's place reached the source: {place}");
    assert_eq!(
        probe_text(&app, "probe-focus-line").split(' ').nth(3),
        Some("true"),
        "the request came from the reading hand-off"
    );
    assert_eq!(probe_text(&app, "probe-dirty"), "dirty false");

    press(&mut app, "probe-fullscreen-enter");
    app.wait_for("id:reading-edit").expect("the edit control");
    press(&mut app, "reading-edit");
    app.wait_for_gone("id:reading-edit", Duration::from_secs(5))
        .expect("reading closes into editing");
    assert_eq!(probe_text(&app, "probe-fullscreen"), "fullscreen false");
    assert_eq!(probe_text(&app, "probe-view"), "view Split");
    assert_eq!(probe_text(&app, "probe-dirty"), "dirty false");
}

const REVISION_SOURCE: &str = "compiles but no check\n";

/// A live Approved Revision over a plain document, with a control that makes
/// a manual edit over the accepted change's own bytes.
#[component]
fn RevisionUndoProbe() -> impl IntoElement {
    let state = AppState::new();
    state.new_document();
    let tab = state.active_tab().expect("the revision document");
    tab.text.set(SharedString::from(REVISION_SOURCE));
    let start = REVISION_SOURCE.find(" but").expect("in the source") as u64;
    let range = mt_core::review::ByteRange::new(start, start + 4).expect("a range");
    let change = mt_core::review::revision::RevisionChange::new(
        "Tighten.",
        vec![mt_core::review::revision::RevisionEdit::new(
            range, " but", ", but",
        )],
    );
    let proposal = mt_core::review::revision::RevisionProposal::validate(
        REVISION_SOURCE,
        mt_core::review::SourceSnapshot::new(0, 0),
        vec![change],
        mt_core::review::revision::RevisionLimits::default(),
    )
    .expect("a valid proposal");
    state.present_revision(proposal);

    let touch_state = state.clone();
    let touch = tab.clone();
    view()
        .w_full()
        .h(relative(1.0))
        .flex_col()
        .child(
            view()
                .flex_row()
                .child(control("probe-touch-hunk", &state, move |state| {
                    state.write_model_text(&touch, "compiles; but no check\n".to_owned());
                    touch_state.focus_editor();
                })),
        )
        .child({
            let presence = notices::StatusPresence::new(state.clone());
            shell_root(state.clone(), presence)
        })
}

fn revision_app() -> Headless {
    let mut config = EngineConfig::new(
        nsh_testing::windowed_root::<RevisionUndoProbe>().tokens(tokens::theme()),
    );
    config.clock = nsh_core::time::Clock::manual(std::time::SystemTime::UNIX_EPOCH);
    config.environment.reduce_motion = true;
    let mut app = Headless::start(config).expect("start the revision probe");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the revision window");
    app.wait_for("label:Markdown source")
        .expect("the source editor");
    app
}

#[test]
fn a_live_revision_decides_mod_z_before_the_tab_history() {
    let mut app = revision_app();
    press(&mut app, "revision-accept");
    wait_for_editor(&mut app, "compiles, but no check");
    app.press_key("mod+z").expect("the ledger takes the key");
    wait_for_editor(&mut app, "compiles but no check");

    press(&mut app, "revision-accept");
    wait_for_editor(&mut app, "compiles, but no check");
    press(&mut app, "probe-touch-hunk");
    wait_for_editor(&mut app, "compiles; but no check");
    app.press_key("mod+z")
        .expect("a refused ledger hands undo to the tab history");
    wait_for_editor(&mut app, "compiles, but no check");
    app.press_key("mod+z")
        .expect("the ledger is placeable again and takes its decision back");
    wait_for_editor(&mut app, "compiles but no check");
}
