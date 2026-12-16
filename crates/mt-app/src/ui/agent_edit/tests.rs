//! Headless inline agent field: selection scope, consent disclosure,
//! one-use consent, the single-span proposal, Accept/Reject, Undo, stale
//! refusal, and Escape.

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use mt_core::agent_edit::{AgentEditAction, RunLimits};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;

use super::*;
use crate::state::{AppState, RequestKind};
use crate::ui::{consent, prims, room};

const TEXT: &str = "Title\n\n  alpha\tbeta  \n\nEnding\n";
const SELECTION: &str = "  alpha\tbeta  \n";

/// Stub directories outlive their app: the compiled image must stay on disk
/// for the whole run, and its sentinels are read after the run ends.
static STUB_DIRS: LazyLock<Mutex<Vec<tempfile::TempDir>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// What a test observes from the engine thread. It is plain data, not a
/// signal: a test may not touch the app's reactive graph from its own thread.
static OBSERVED: Mutex<Option<Observed>> = Mutex::new(None);
/// One agent-edit UI test at a time, so the observation slot is unambiguous.
static SERIAL: Mutex<()> = Mutex::new(());

#[derive(Default, Clone)]
struct Observed {
    dir: PathBuf,
    digest: String,
    exe: PathBuf,
    path: PathBuf,
    text: String,
    dirty: bool,
    status: String,
    pending: bool,
    proposal: bool,
    proposal_stored: bool,
    scope_empty: String,
    scope_whole: String,
    context_bytes: u64,
    selection_bytes: u64,
}

fn current_observation() -> Observed {
    OBSERVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .unwrap_or_default()
}

fn publish(update: impl FnOnce(&mut Observed)) {
    let mut slot = OBSERVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    update(slot.get_or_insert_with(Observed::default));
}

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn selection() -> (usize, usize) {
    let start = TEXT.find(SELECTION).expect("the selection");
    (start, start + SELECTION.len())
}

fn expected_after_accept() -> String {
    format!("\n{SELECTION}\t")
}

fn sentinels(dir: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
        .filter(|name| name.starts_with("spawned-"))
        .collect()
}

/// Compile the one stub, trust exactly the copy this app will run, and keep
/// the directory alive for the process.
fn trust_stub(state: &AppState, mode: &str, approved: bool) {
    let directory = tempfile::tempdir().expect("a stub directory");
    let copy =
        mt_core::agent_edit::test_support::stub_copy(directory.path(), mode).expect("a stub copy");
    let exe = copy.clone();
    let image = mt_core::agent_edit::test_support::trusted_image(&copy).expect("a digest");
    let images = if approved { vec![image] } else { Vec::new() };
    let runtime = mt_core::agent_edit::test_support::runtime(
        copy,
        images,
        RunLimits {
            timeout: Duration::from_secs(20),
            ..RunLimits::default()
        },
    );
    state.install_agent_edit_runtime_for_test(runtime);
    publish(|observed| {
        observed.dir = directory.path().to_path_buf();
        observed.digest = mt_core::hex::encode(&image.sha256());
        observed.exe = exe;
    });
    STUB_DIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .push(directory);
}

fn observe(state: &AppState) {
    let state = state.clone();
    effect(move || {
        let tab = state.active_tab();
        let path = tab.as_ref().map(|tab| tab.path.clone()).unwrap_or_default();
        let text = tab
            .as_ref()
            .map(|tab| tab.text.get().to_string())
            .unwrap_or_default();
        let dirty = tab.as_ref().is_some_and(|tab| tab.dirty.get());
        let status = state
            .agent_edit_status
            .with(|status| status.clone().unwrap_or_default().to_string());
        let pending = state.pending_consent_kind() == Some(RequestKind::AgentEdit);
        let proposal = state.agent_edit_active_view().is_some();
        let proposal_stored = state.agent_edit_view.with(|view| view.is_some());
        publish(|observed| {
            observed.path = path;
            observed.text = text;
            observed.dirty = dirty;
            observed.status = status;
            observed.pending = pending;
            observed.proposal = proposal;
            observed.proposal_stored = proposal_stored;
        });
    });
}

fn new_document_state(mode: &str, dirty: bool) -> AppState {
    *OBSERVED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    let state = AppState::new();
    state.new_document();
    if let Some(tab) = state.active_tab() {
        tab.text.set(SharedString::from(TEXT.to_owned()));
        tab.revision.update(|revision| *revision += 1);
        tab.dirty.set(dirty);
    }
    trust_stub(&state, mode, true);
    state
}

fn auto_send_state(mode: &str, dirty: bool) -> AppState {
    let state = new_document_state(mode, dirty);
    observe(&state);
    let (start, end) = selection();
    state.begin_agent_edit_for_test(start, end, AgentEditAction::Rewrite);
    let send_state = state.clone();
    effect(move || {
        if send_state.pending_consent_kind() == Some(RequestKind::AgentEdit) {
            send_state.send_agent_edit();
        }
    });
    state
}

fn start<C: Component>() -> Headless
where
    C::Props: Default,
{
    let mut app = Headless::start(EngineConfig::new(nsh_testing::windowed_root::<C>()))
        .expect("start the harness");
    app.set_viewport(nsh_core::Size::new(Points(1_200.0), Points(900.0)))
        .expect("viewport");
    app
}

#[component]
fn ConsentProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    observe(&state);
    let (start, end) = selection();
    state.begin_agent_edit_for_test(start, end, AgentEditAction::Tighten);
    let card_state = state.clone();
    view().w(px(1_200.0)).h(px(900.0)).child(when(
        move || card_state.consent_open(),
        move || consent::card(state.clone(), Language::English),
    ))
}

#[test]
fn the_consent_card_discloses_the_verified_image_argv_and_bytes() {
    let _serial = serial();
    let mut app = start::<ConsentProbe>();
    app.wait_for("id:consent-agent")
        .expect("the agent disclosure");
    assert!(app.shows("Run the local coding agent?"), "headline");
    for flag in ["--no-tools", "--no-context-files", "--no-approve"] {
        assert!(
            app.wait_for(&format!("id:consent-agent-flags >> text:/{flag}/"))
                .is_ok(),
            "{flag} is disclosed: {:?}",
            app.screen().texts()
        );
    }
    assert!(app.shows("pi 1.10.0"), "the profile and its version");
    assert!(app.shows("inline-edit-stub"), "the model id");
    assert!(
        app.shows("http://127.0.0.1:9/v1"),
        "the configured endpoint"
    );
    for token in ["--agent-dir", "--provider", "--model inline-edit-stub"] {
        assert!(
            app.wait_for(&format!("id:consent-agent-argv >> text:/{token}/"))
                .is_ok(),
            "{token} is in the disclosed full argv: {:?}",
            app.screen().texts()
        );
    }
    assert!(
        app.shows(&current_observation().digest),
        "the exact image digest"
    );
    let exe = std::fs::canonicalize(current_observation().exe).expect("the stub's final path");
    let exe = exe.to_string_lossy().into_owned();
    let exe = exe.strip_prefix(r"\\?\").unwrap_or(&exe);
    assert!(app.shows(exe), "the verified executable path");
    assert!(
        app.shows(&format!("{} B", SELECTION.len())),
        "the exact selected byte count"
    );
    assert!(app.shows("Selection only"), "selection-only by default");
    assert!(
        app.shows("The local agent is configured with your model endpoint and may forward these bytes to a remote model."),
        "the remote-forwarding notice"
    );
}

#[test]
fn cancelling_consent_spawns_nothing_and_leaves_the_buffer_alone() {
    let _serial = serial();
    let mut app = start::<ConsentProbe>();
    app.wait_for("id:consent-agent").expect("the card");
    app.press("id:consent-cancel-button").expect("cancel");
    app.wait_for_gone("id:consent-agent", Duration::from_secs(5))
        .expect("the card closed");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "the buffer is byte-identical");
    assert!(!observed.dirty, "an untouched buffer stays clean");
    assert!(!observed.pending);
    assert!(
        sentinels(&observed.dir).is_empty(),
        "no process ran: {:?}",
        sentinels(&observed.dir)
    );
}

#[component]
fn ScopeProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    observe(&state);
    let (start, _) = selection();
    state.begin_agent_edit_for_test(start, start, AgentEditAction::Tighten);
    let empty = state
        .agent_edit_status
        .with(|status| status.clone().unwrap_or_default().to_string());
    state.begin_agent_edit_for_test(0, TEXT.len(), AgentEditAction::Rewrite);
    let whole = state
        .agent_edit_status
        .with(|status| status.clone().unwrap_or_default().to_string());
    publish(|observed| {
        observed.scope_empty = empty;
        observed.scope_whole = whole;
    });
    field(state, Language::English)
}

#[test]
fn empty_and_whole_document_selections_never_open_consent() {
    let _serial = serial();
    let mut app = start::<ScopeProbe>();
    app.first_render().expect("render the probe");
    let observed = current_observation();
    assert!(
        observed.scope_empty.contains("Select the text"),
        "{}",
        observed.scope_empty
    );
    assert!(
        observed.scope_whole.contains("selection-scoped"),
        "{}",
        observed.scope_whole
    );
    assert!(!observed.pending, "no consent card waits");
    assert!(sentinels(&observed.dir).is_empty(), "nothing ran");
}

#[component]
fn UnverifiedProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    trust_stub(&state, "echo", false);
    observe(&state);
    let (start, end) = selection();
    state.begin_agent_edit_for_test(start, end, AgentEditAction::Tighten);
    field(state, Language::English)
}

#[test]
fn an_unverified_adapter_is_refused_without_running_anything() {
    let _serial = serial();
    let mut app = start::<UnverifiedProbe>();
    app.first_render().expect("render the probe");
    app.wait_until("the refused adapter", Duration::from_secs(10), |_| {
        current_observation()
            .status
            .contains("No verified local coding agent")
    })
    .expect("the refusal notice");
    let observed = current_observation();
    assert!(
        observed.status.contains("No verified local coding agent"),
        "{}",
        observed.status
    );
    assert!(!observed.pending);
    assert!(sentinels(&observed.dir).is_empty());
}

#[component]
fn ContextProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    observe(&state);
    state.agent_edit_include_context.set(true);
    let start = TEXT.find("alpha").expect("the word");
    let end = start + "alpha".len();
    state.begin_agent_edit_for_test(start, end, AgentEditAction::Rewrite);
    let disclosure_state = state.clone();
    effect(move || {
        if let Some(disclosure) = disclosure_state.pending_agent_edit_disclosure() {
            publish(|observed| {
                observed.selection_bytes = disclosure.selection_bytes();
                observed.context_bytes = disclosure.context_bytes();
            });
        }
    });
    field(state, Language::English)
}

#[test]
fn the_disclosure_counts_selection_and_opted_in_context() {
    let _serial = serial();
    let mut app = start::<ContextProbe>();
    app.first_render().expect("render the probe");
    app.wait_until("the disclosure counts", Duration::from_secs(10), |_| {
        current_observation().selection_bytes == 5
    })
    .expect("the prepared disclosure");
    let observed = current_observation();
    assert_eq!(observed.selection_bytes, 5);
    assert!(
        observed.context_bytes > observed.selection_bytes,
        "the enclosing paragraph is strictly more bytes: {}",
        observed.context_bytes
    );
}

#[component]
fn FreshConsentProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    observe(&state);
    let (start, end) = selection();
    state.begin_agent_edit_for_test(start, end, AgentEditAction::Tighten);
    state.cancel_agent_edit();
    state.begin_agent_edit_for_test(start, end, AgentEditAction::Rewrite);
    field(state, Language::English)
}

#[test]
fn every_invocation_needs_fresh_consent() {
    let _serial = serial();
    let mut app = start::<FreshConsentProbe>();
    app.first_render().expect("render the probe");
    let observed = current_observation();
    assert!(observed.pending, "the second invocation waits for consent");
    assert!(sentinels(&observed.dir).is_empty());
}

#[component]
fn BarProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    observe(&state);
    let open = state.clone();
    let dismiss = state.clone();
    let field_state = state.clone();
    let field_condition = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(when(
            move || field_condition.agent_edit_field_open(),
            move || field(field_state.clone(), Language::English),
        ))
        .child(
            view()
                .test_id("probe-open")
                .focusable(false)
                .on_press(move |_: &PressEvent| open.open_agent_edit())
                .child(prims::rest("open")),
        )
        .child(
            view()
                .test_id("probe-dismiss")
                .focusable(false)
                .on_press(move |_: &PressEvent| dismiss.dismiss_agent_edit())
                .child(prims::rest("dismiss")),
        )
}

#[test]
fn the_bar_opens_and_dismisses_without_disclosing_anything() {
    let _serial = serial();
    let mut app = start::<BarProbe>();
    app.wait_for("id:probe-open").expect("probe rendered");
    app.wait_for_gone("id:agent-edit-field", Duration::from_secs(2))
        .expect("closed at first");
    app.press("id:probe-open").expect("open");
    app.wait_for("id:agent-edit-bar").expect("the bar");
    assert!(!current_observation().pending, "nothing is disclosed yet");
    app.press_key("escape").expect("escape closes the bar");
    app.wait_for_gone("id:agent-edit-bar", Duration::from_secs(2))
        .expect("escape closed the bar");
    app.press("id:probe-open").expect("open again");
    app.wait_for("id:agent-edit-bar").expect("the bar");
    app.press("id:probe-dismiss").expect("dismiss");
    app.wait_for_gone("id:agent-edit-bar", Duration::from_secs(2))
        .expect("dismissed");
}

#[component]
fn RunProbe() -> impl IntoElement {
    let state = auto_send_state("echo", false);
    state.source_editor_focused.set(true);
    room::bind_editor_history(&state);
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
}

#[test]
fn accepting_replaces_only_the_selection_and_undo_restores_it() {
    let _serial = serial();
    let mut app = start::<RunProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    assert!(app.wait_for("id:agent-edit-before").is_ok());
    assert!(app.wait_for("id:agent-edit-after").is_ok());
    app.press("id:agent-edit-accept").expect("accept");
    let observed = current_observation();
    let expected = format!(
        "{}{}{}",
        &TEXT[..selection().0],
        expected_after_accept(),
        &TEXT[selection().1..]
    );
    assert_eq!(observed.text, expected, "only the selected bytes changed");
    assert!(observed.dirty, "the tab is dirty, not saved");
    assert!(!observed.proposal, "the proposal is consumed");
    app.press_key("mod+z").expect("undo");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "undo restores the reviewed bytes");
}

#[component]
fn DirtyProbe() -> impl IntoElement {
    let state = auto_send_state("echo", true);
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
}

#[test]
fn rejecting_keeps_the_buffer_and_its_dirty_state() {
    let _serial = serial();
    let mut app = start::<DirtyProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    app.press("id:agent-edit-reject").expect("reject");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "byte-identical");
    assert!(observed.dirty, "an initially dirty buffer stays dirty");
}

#[test]
fn rejecting_a_clean_tab_keeps_it_clean() {
    let _serial = serial();
    let mut app = start::<RunProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    app.press("id:agent-edit-reject").expect("reject");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "byte-identical");
    assert!(!observed.dirty, "a clean tab stays clean");
}

#[component]
fn EditThenAcceptProbe() -> impl IntoElement {
    let state = auto_send_state("echo", false);
    let edit = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
        .child(
            view()
                .test_id("probe-edit")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    if let Some(tab) = edit.active_tab() {
                        let next = tab.text.get().replace("alpha", "ALPHA");
                        tab.text.set(SharedString::from(next));
                        tab.revision.update(|revision| *revision += 1);
                        edit.note_edit(tab.id);
                    }
                })
                .child(prims::rest("edit")),
        )
}

#[test]
fn editing_the_selection_while_the_proposal_is_shown_refuses_accept() {
    let _serial = serial();
    let mut app = start::<EditThenAcceptProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    app.press("id:probe-edit").expect("edit the selected bytes");
    app.press("id:agent-edit-accept").expect("accept");
    app.wait_for_within("id:agent-edit-status", Duration::from_secs(10))
        .expect("a status notice");
    let observed = current_observation();
    assert!(
        observed
            .status
            .contains("The document changed while the local agent ran"),
        "{}",
        observed.status
    );
    assert!(
        observed.text.contains("ALPHA"),
        "the manual edit is untouched: {:?}",
        observed.text
    );
}

#[component]
fn EditElsewhereThenAcceptProbe() -> impl IntoElement {
    let state = auto_send_state("echo", false);
    let edit = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
        .child(
            view()
                .test_id("probe-edit")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    if let Some(tab) = edit.active_tab() {
                        let next = format!("{}outside", tab.text.get());
                        tab.text.set(SharedString::from(next));
                        tab.revision.update(|revision| *revision += 1);
                        edit.note_edit(tab.id);
                    }
                })
                .child(prims::rest("edit")),
        )
}

#[test]
fn an_edit_outside_the_selection_while_the_proposal_is_shown_refuses_accept() {
    let _serial = serial();
    let mut app = start::<EditElsewhereThenAcceptProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    app.press("id:probe-edit")
        .expect("edit outside the selection");
    app.press("id:agent-edit-accept").expect("accept");
    app.wait_for_within("id:agent-edit-status", Duration::from_secs(10))
        .expect("a stale notice");
    let observed = current_observation();
    assert!(
        observed
            .status
            .contains("The document changed while the local agent ran"),
        "{}",
        observed.status
    );
    assert!(
        observed.text.ends_with("outside"),
        "the outside edit is untouched: {:?}",
        observed.text
    );
    assert!(
        !observed.text.contains(&expected_after_accept()[1..]),
        "the agent replacement was not applied"
    );
}

#[component]
fn StaleProbe() -> impl IntoElement {
    let state = auto_send_state("slow", false);
    let edit = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
        .child(
            view()
                .test_id("probe-edit")
                .focusable(false)
                .on_press(move |_: &PressEvent| {
                    if let Some(tab) = edit.active_tab() {
                        let next = format!("{}x", tab.text.get());
                        tab.text.set(SharedString::from(next));
                        tab.revision.update(|revision| *revision += 1);
                        edit.note_edit(tab.id);
                    }
                })
                .child(prims::rest("edit")),
        )
}

#[test]
fn an_edit_during_the_run_refuses_the_proposal() {
    let _serial = serial();
    let mut app = start::<StaleProbe>();
    app.wait_for("id:agent-edit-busy").expect("the run started");
    app.press("id:probe-edit")
        .expect("edit while the agent runs");
    app.wait_for_within("id:agent-edit-status", Duration::from_secs(30))
        .expect("a status notice");
    let observed = current_observation();
    assert!(
        observed
            .status
            .contains("document changed while the local agent ran"),
        "the stale notice: {:?}",
        observed.status
    );
    assert!(!observed.proposal, "no proposal is shown");
    assert!(
        observed.text.ends_with('x'),
        "the edited buffer is untouched"
    );
}

#[component]
fn EscapeProbe() -> impl IntoElement {
    let state = auto_send_state("sleep", false);
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
}

#[test]
fn escape_cancels_the_run_and_discards_late_output() {
    let _serial = serial();
    let mut app = start::<EscapeProbe>();
    app.wait_for("id:agent-edit-busy").expect("the run started");
    #[cfg(windows)]
    let dir = current_observation().dir;
    #[cfg(windows)]
    {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !sentinels(&dir).iter().any(|name| name == "spawned-sleep") {
            assert!(
                std::time::Instant::now() < deadline,
                "the stub never started: {:?}",
                sentinels(&dir)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    app.catch_up();
    app.press_key("escape").expect("escape");
    app.wait_for_within("id:agent-edit-status", Duration::from_secs(10))
        .expect("a status notice");
    let observed = current_observation();
    assert!(
        observed.status.contains("Cancelled"),
        "the cancel notice: {:?}",
        observed.status
    );
    assert!(!observed.proposal);
    assert_eq!(observed.text, TEXT);
    #[cfg(windows)]
    assert!(
        sentinels(&dir).iter().any(|name| name == "spawned-sleep"),
        "the stub had run before it was killed: {:?}",
        sentinels(&dir)
    );
}

#[component]
fn FileProbe() -> impl IntoElement {
    let state = AppState::new();
    observe(&state);
    let path = crate::ui::test_support::probe_file("agent-edit-accept", "agent-edit.md", || {
        TEXT.to_owned()
    });
    state.open_file(path);
    trust_stub(&state, "echo", true);
    let begin = state.clone();
    let started = signal(false);
    effect(move || {
        if begin.active_tab().is_some() && !started.get() {
            started.set(true);
            let (start, end) = selection();
            begin.begin_agent_edit_for_test(start, end, AgentEditAction::Rewrite);
        }
    });
    let send = state.clone();
    effect(move || {
        if send.pending_consent_kind() == Some(RequestKind::AgentEdit) {
            send.send_agent_edit();
        }
    });
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
}

#[test]
fn a_file_backed_document_is_not_saved_by_accept() {
    let _serial = serial();
    let mut app = start::<FileProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    let path = current_observation().path;
    let before = std::fs::read_to_string(&path).expect("the fixture");
    app.press("id:agent-edit-accept").expect("accept");
    let observed = current_observation();
    assert!(observed.dirty);
    assert_ne!(observed.text, TEXT, "the buffer changed");
    assert_eq!(
        std::fs::read_to_string(&path).expect("the fixture"),
        before,
        "accept never writes to disk"
    );
}

#[test]
fn a_disk_change_after_the_proposal_refuses_accept() {
    let _serial = serial();
    let mut app = start::<FileProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    let path = current_observation().path;
    std::fs::write(&path, format!("{TEXT}external")).expect("an external change");
    app.press("id:agent-edit-accept").expect("accept");
    app.wait_for_within("id:agent-edit-status", Duration::from_secs(10))
        .expect("the disk notice");
    let observed = current_observation();
    assert!(
        observed.status.contains("changed on disk"),
        "{}",
        observed.status
    );
    assert_eq!(observed.text, TEXT, "the buffer is untouched");
}

#[component]
fn DiskDuringRunProbe() -> impl IntoElement {
    let state = AppState::new();
    observe(&state);
    let path =
        crate::ui::test_support::probe_file("agent-edit-disk", "agent-edit.md", || TEXT.to_owned());
    state.open_file(path);
    trust_stub(&state, "slow", true);
    let begin = state.clone();
    let started = signal(false);
    effect(move || {
        if begin.active_tab().is_some() && !started.get() {
            started.set(true);
            let (start, end) = selection();
            begin.begin_agent_edit_for_test(start, end, AgentEditAction::Rewrite);
        }
    });
    let send = state.clone();
    effect(move || {
        if send.pending_consent_kind() == Some(RequestKind::AgentEdit) {
            send.send_agent_edit();
        }
    });
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(field(state, Language::English))
}

#[test]
fn a_disk_change_during_the_run_refuses_the_proposal() {
    let _serial = serial();
    let mut app = start::<DiskDuringRunProbe>();
    app.wait_for("id:agent-edit-busy").expect("the run started");
    app.wait_until("the tab path", Duration::from_secs(5), |_| {
        !current_observation().path.as_os_str().is_empty()
    })
    .expect("the file-backed tab");
    // Let preparation finish and the 400 ms stub run begin before changing the
    // file, so the notice comes from the present-time disk stamp.
    std::thread::sleep(Duration::from_millis(200));
    let path = current_observation().path;
    std::fs::write(&path, format!("{TEXT}external")).expect("an external change");
    app.wait_until("the disk notice", Duration::from_secs(30), |_| {
        current_observation().status.contains("changed on disk")
    })
    .expect("the disk notice");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "the buffer is untouched");
    assert!(!observed.proposal, "no proposal is shown");
}

#[test]
fn escape_rejects_a_shown_proposal_without_touching_the_buffer() {
    let _serial = serial();
    let mut app = start::<RunProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal");
    app.press_key("escape").expect("escape");
    app.wait_for_gone("id:agent-edit-proposal", Duration::from_secs(10))
        .expect("the proposal closed");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "the buffer is byte-identical");
    assert!(!observed.dirty, "a clean tab stays clean");
}

#[component]
fn InactiveProposalProbe() -> impl IntoElement {
    let state = new_document_state("echo", false);
    observe(&state);
    let owner = state.active.get().expect("the document");
    let begin = state.clone();
    let started = signal(false);
    effect(move || {
        if begin.active_tab().is_some() && !started.get() {
            started.set(true);
            let (start, end) = selection();
            begin.begin_agent_edit_for_test(start, end, AgentEditAction::Rewrite);
        }
    });
    let send = state.clone();
    effect(move || {
        if send.pending_consent_kind() == Some(RequestKind::AgentEdit) {
            send.send_agent_edit();
        }
    });
    let field_state = state.clone();
    let field_condition = state.clone();
    let other = state.clone();
    let back = state.clone();
    let open = state.clone();
    view()
        .w(px(1_200.0))
        .h(px(900.0))
        .child(when(
            move || field_condition.agent_edit_field_open(),
            move || field(field_state.clone(), Language::English),
        ))
        .child(
            view()
                .test_id("probe-other")
                .focusable(false)
                .on_press(move |_: &PressEvent| other.new_document())
                .child(prims::rest("other")),
        )
        .child(
            view()
                .test_id("probe-back")
                .focusable(false)
                .on_press(move |_: &PressEvent| back.set_active(owner))
                .child(prims::rest("back")),
        )
        .child(
            view()
                .test_id("probe-open")
                .focusable(false)
                .on_press(move |_: &PressEvent| open.open_agent_edit())
                .child(prims::rest("open")),
        )
}

#[test]
fn escape_and_keys_on_another_tab_leave_the_inactive_proposal_alone() {
    let _serial = serial();
    let mut app = start::<InactiveProposalProbe>();
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(30))
        .expect("the proposal on its own tab");
    app.press("id:probe-other").expect("another tab");
    app.wait_for_gone("id:agent-edit-field", Duration::from_secs(10))
        .expect("the other tab shows no inline field");
    app.press_key("escape").expect("escape elsewhere");
    app.press_key("a").expect("accept elsewhere");
    app.press_key("r").expect("reject elsewhere");
    let observed = current_observation();
    assert_eq!(observed.text, "", "the new tab is untouched");
    assert!(!observed.proposal, "no proposal is shown on this tab");
    assert!(
        observed.proposal_stored,
        "the inactive tab's proposal was not rejected"
    );
    app.press("id:probe-open")
        .expect("open inline editing on this tab");
    app.wait_for("id:agent-edit-bar")
        .expect("the other tab's prompt bar opens over its own empty proposal");
    app.press_key("escape").expect("close this tab's bar");
    app.wait_for_gone("id:agent-edit-bar", Duration::from_secs(10))
        .expect("this tab's bar closed");
    assert!(
        current_observation().proposal_stored,
        "closing this tab's bar did not reject the inactive proposal"
    );
    app.press("id:probe-back").expect("back to the owner");
    app.wait_for_within("id:agent-edit-proposal", Duration::from_secs(10))
        .expect("the proposal returns with its tab");
    let observed = current_observation();
    assert_eq!(observed.text, TEXT, "the owner tab is untouched");
}
