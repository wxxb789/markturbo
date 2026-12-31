use std::ffi::OsStr;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use mt_core::test_support::loopback::{CannedResponse, LoopbackEndpoint, serve};
use nsh_core::{
    EventKind, EventPayload, KeyEvent,
    element::{Idiom, Os, SharedString},
    keymap::Modifiers,
    time::Clock,
};
use nsh_engine::{EngineConfig, Points, Root};
use nsh_testing::{Headless, Screen};

const SOURCE: &str = "Original\n";

const EDITOR: &str = "label:Markdown source";

/// How long one pumped frame waits for the app before the loop looks again.
const STEP: Duration = Duration::from_millis(25);

/// How long one wait's closing engine round-trip may take.
const ROUND_TRIP: Duration = Duration::from_secs(5);

fn pump(app: &mut Headless) {
    app.next_change(STEP).expect("settle while waiting");
}

/// Waits until `done` holds for what the app shows, advancing it between
/// looks: `Headless::wait_until()` only looks again after a batch, so on the
/// system clock a marker a background thread sets without scheduling UI work
/// can time out while the condition already holds. The wait ends with one
/// engine round-trip first (`Headless::catch_up` alone only drains the
/// batches already queued), so the UI that follows the marker is applied
/// before the caller's assertions read the screen.
fn wait_for_marker(
    app: &mut Headless,
    what: &str,
    timeout: Duration,
    done: impl Fn(&Screen) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        if done(app.screen()) {
            round_trip(app, what);
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: {:?} on screen",
            app.screen().texts()
        );
        pump(app);
    }
}

/// One engine round-trip: the engine queues the batches for everything it had
/// run, and the screen applies them once it answers. A gone engine applies
/// nothing more.
fn round_trip(app: &mut Headless, what: &str) {
    use std::sync::mpsc::RecvTimeoutError;

    let engine = app.engine().control();
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    match received.recv_timeout(ROUND_TRIP) {
        Ok(()) | Err(RecvTimeoutError::Disconnected) => app.catch_up(),
        Err(RecvTimeoutError::Timeout) => {
            panic!("{what}: the engine never finished its round-trip")
        }
    }
}

static ENV_LOCK: Mutex<()> = Mutex::new(());

struct AppFixture {
    config: tempfile::TempDir,
    _lock: MutexGuard<'static, ()>,
}

impl AppFixture {
    fn new() -> Self {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let config = tempfile::tempdir().expect("config dir");
        let fixture = Self {
            config,
            _lock: lock,
        };
        fixture.set_var("MARKTURBO_CONFIG_DIR", fixture.config());
        fixture.set_var("MARKTURBO_DATA_DIR", fixture.config().join("data"));
        fixture.set_var(
            "MARKTURBO_TEST_LOCK_NAMESPACE",
            std::process::id().to_string(),
        );
        fixture
    }

    fn config(&self) -> &Path {
        self.config.path()
    }

    fn set_var(&self, name: &str, value: impl AsRef<OsStr>) {
        // SAFETY: `ENV_LOCK` is held, so one test at a time touches the environment.
        unsafe { std::env::set_var(name, value) };
    }
}

/// The app on `plan.md`, on `os`. With `provider` the settings point Review
/// at a loopback provider that answers with no findings, and the app runs on
/// a manual clock under reduced motion, so the hold's charge runs only as far
/// as the test moves it. The directories live as long as the returned guards.
fn start(
    fixture: &AppFixture,
    provider: Option<&LoopbackEndpoint>,
    os: Os,
) -> (Headless, tempfile::TempDir) {
    let directory = tempfile::tempdir().expect("document dir");
    let document = directory.path().join("plan.md");
    std::fs::write(&document, SOURCE).expect("write document");
    if let Some(provider) = provider {
        let base_url = provider.base_url();
        let endpoint = mt_core::model::EndpointIdentity::parse(
            mt_core::model::Provider::OpenAiChat,
            Some(base_url),
        )
        .expect("endpoint");
        let identity = endpoint.credential_target();
        std::fs::write(
            fixture.config().join("settings.toml"),
            format!(
                "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\n"
            ),
        )
        .expect("write settings");
    }
    fixture.set_var("CODEX_HOME", fixture.config().join("codex"));
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
    fixture.set_var("MARKTURBO_OPEN", &document);
    let mut engine = EngineConfig::new(Root::of::<mt_app::App>());
    engine.environment.os = os;
    engine.environment.idiom = Idiom::Desktop;
    if provider.is_some() {
        engine.clock = Clock::manual(SystemTime::now());
        engine.environment.reduce_motion = true;
    }
    let mut app = Headless::start(engine).expect("start the app");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("the fixture viewport");
    app.wait_for(EDITOR).expect("the source editor");
    app.settle();
    (app, directory)
}

fn sent(app: &Headless) -> bool {
    app.screen()
        .matches("text:/^Sent · /")
        .expect("the selector")
}

/// One raw `KeyDown`/`KeyUp` on the focused card, as the platform's
/// focused-view delivery sends it (the headless backend delivers raw keys on
/// `Os::Linux`, as the Windows host does for a focused custom view).
fn card_key(app: &mut Headless, key: &str, down: bool, modifiers: Modifiers, repeat: bool) {
    let id = app.screen().id("id:consent-card").expect("the card");
    let mut event = KeyEvent::default();
    event.key = SharedString::from(key.to_owned());
    event.modifiers = modifiers;
    event.repeat = repeat;
    let engine = app.engine().control();
    engine.dispatch_event(
        id,
        if down {
            EventKind::KeyDown
        } else {
            EventKind::KeyUp
        },
        EventPayload::Key(event),
    );
    let (sent, received) = std::sync::mpsc::channel();
    engine.flush(move |_| {
        let _ = sent.send(());
    });
    received
        .recv_timeout(Duration::from_secs(5))
        .expect("the key flushed");
    app.catch_up();
}

fn ctrl_enter() -> Modifiers {
    Modifiers {
        ctrl: true,
        ..Modifiers::default()
    }
}

/// The app with the consent card opened by `Ctrl+Enter` from the editor.
fn open_card_with_ctrl_enter(
    fixture: &AppFixture,
    os: Os,
) -> (Headless, tempfile::TempDir, LoopbackEndpoint) {
    let provider = loopback_provider();
    let (mut app, directory) = start(fixture, Some(&provider), os);
    app.type_text(EDITOR, "").expect("focus the editor");
    app.press_key("ctrl+enter").expect("ctrl+enter");
    app.wait_for("id:consent-card").expect("the card opened");
    (app, directory, provider)
}

#[test]
fn the_ctrl_enter_that_opens_the_card_never_sends_it() {
    let fixture = AppFixture::new();
    let (mut app, _directory, _provider) = open_card_with_ctrl_enter(&fixture, Os::Linux);

    // The same key stays down for well past the charge a send needs. The
    // opening press reached the focus before the card existed; its
    // auto-repeats carry `repeat` and must not charge it. The headless source
    // reports no repeats, so the test plays the opening hold as the platform
    // does.
    for _ in 0..40 {
        card_key(&mut app, "Enter", true, ctrl_enter(), true);
        app.run_for(Duration::from_millis(33))
            .expect("the next repeat");
    }
    assert!(!sent(&app), "the key that opened the card sent it");
    assert!(app.shows("Send for review?"), "the card is still waiting");

    // Let go, then a deliberate hold at once: that one sends.
    card_key(&mut app, "Enter", false, ctrl_enter(), false);
    card_key(&mut app, "Enter", true, ctrl_enter(), false);
    app.run_for(Duration::from_millis(1_500))
        .expect("the fresh hold");
    assert!(
        sent(&app),
        "a fresh hold after the release sends: {:?}",
        app.screen().texts()
    );
}

// While a consent card is open it is modal: the room's own shortcuts are
// inert, so no picker opens and no tab closes during a charge, and the
// charge itself is one unbroken press.
#[test]
fn a_waiting_consent_card_keeps_the_room_shortcuts_inert() {
    let fixture = AppFixture::new();
    let (mut app, _directory, _provider) = open_card_with_ctrl_enter(&fixture, Os::Linux);

    // `Ctrl+,` is inert too: Settings never opens under the card.
    app.press_key("ctrl+,").expect("the settings shortcut");
    wait_for_marker(
        &mut app,
        "the card to hold the settings shortcut",
        Duration::from_secs(5),
        |screen| screen.matches("id:consent-card").unwrap_or(false),
    );
    assert_eq!(
        app.screen().matches("id:settings-page"),
        Ok(false),
        "Settings opened under the consent card: {:?}",
        app.screen().texts()
    );

    // A deliberate hold is underway.
    card_key(&mut app, "Enter", true, ctrl_enter(), false);
    app.run_for(Duration::from_millis(300)).expect("held");

    // The platform has file dialogs: a request would be recorded.
    app.on_open_dialog(Vec::new()).expect("file dialogs");
    app.press_key("ctrl+o").expect("the folder shortcut");
    wait_for_marker(
        &mut app,
        "the card to hold the folder shortcut",
        Duration::from_secs(5),
        |screen| screen.matches("id:consent-card").unwrap_or(false),
    );
    assert!(
        app.screen().file_requests().is_empty(),
        "the folder picker opened during the charge: {:?}",
        app.screen().file_requests()
    );
    app.press_key("ctrl+w").expect("the tab-close shortcut");
    wait_for_marker(
        &mut app,
        "the card to hold the tab-close shortcut",
        Duration::from_secs(5),
        |screen| screen.matches("id:consent-card").unwrap_or(false),
    );
    assert_eq!(
        app.screen().matches("id:title-file"),
        Ok(true),
        "the card's tab was closed: {:?}",
        app.screen().texts()
    );
    assert_eq!(
        app.screen().matches("id:consent-card"),
        Ok(true),
        "the card stays while the hold runs"
    );

    // The hold was one unbroken press: the inert shortcuts changed nothing,
    // and the charge completed at its own deadline.
    app.run_for(Duration::from_millis(600))
        .expect("the rest of the charge");
    assert!(
        sent(&app),
        "the unbroken hold sent after the shortcuts did nothing: {:?}",
        app.screen().texts()
    );
}

fn loopback_provider() -> LoopbackEndpoint {
    serve(1, |_, _| {
        let review = serde_json::json!({
            "schema_version": "review-v1",
            "scope": {"kind": "document"},
            "understood_intent": {
                "stated_goal": "keep the document intent",
                "relevant_context": [],
                "constraints": [],
                "non_goals": [],
                "expected_deliverable": "a reviewed document",
                "success_evidence": [],
                "inferred_assumptions": [],
                "unresolved_decisions": []
            },
            "findings": [],
            "clarification_questions": []
        })
        .to_string();
        CannedResponse::json(
            serde_json::json!({
                "id": "chatcmpl-review",
                "object": "chat.completion",
                "model": "review-model",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": review},
                    "finish_reason": "stop"
                }]
            })
            .to_string(),
        )
    })
}

#[test]
fn a_close_press_quits_a_clean_app_and_guards_unsaved_changes() {
    let fixture = AppFixture::new();
    let (mut app, _directory) = start(&fixture, None, Os::Windows);
    app.press_window_close("main").expect("press close");
    assert!(app.quit(), "a clean app quits");

    let (mut app, _directory) = start(&fixture, None, Os::Windows);
    app.type_text(EDITOR, "unsaved").expect("dirty the tab");
    app.settle();
    app.press_window_close("main").expect("press close");
    app.wait_for("id:guard-card").expect("the guard");
    assert!(!app.quit(), "unsaved changes keep the app running");
    let window = app.window_state("main").expect("the main window");
    assert!(window.is_some_and(|window| window.visible));
}
