use std::{
    cell::OnceCell,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use nsh_core::element::{Idiom, Os};
use nsh_engine::{EngineConfig, Points};
use nsh_testing::Headless;

const EDITOR: &str = "label:Markdown source";

/// Every launch reads its directories from the environment, so a test owns the
/// environment for as long as its thread and app live.
fn lock_env() {
    static ENV: Mutex<()> = Mutex::new(());
    thread_local!(static HELD: OnceCell<MutexGuard<'static, ()>> = const { OnceCell::new() });
    HELD.with(|held| {
        held.get_or_init(|| ENV.lock().unwrap_or_else(PoisonError::into_inner));
    });
}

fn launch(home: &Path, document: Option<&Path>, ready: &str) -> Headless {
    lock_env();
    // SAFETY: `lock_env` is held, and this test's earlier apps are gone.
    unsafe {
        std::env::set_var("MARKTURBO_CONFIG_DIR", home.join("config"));
        std::env::set_var("MARKTURBO_DATA_DIR", home.join("data"));
        match document {
            Some(document) => std::env::set_var("MARKTURBO_OPEN", document),
            None => std::env::remove_var("MARKTURBO_OPEN"),
        }
    }
    let ui_sets = vec![nsh_base::registry(), mt_app::registry()];
    let entry = concat!(env!("CARGO_MANIFEST_DIR"), "/App.tsx");
    let bundle = nsh_testing::compile_tsx(entry, &ui_sets).expect("bundle App.tsx");
    let mut engine = EngineConfig {
        ui_sets,
        ..EngineConfig::new(bundle)
    };
    engine.environment.os = Os::Windows;
    engine.environment.idiom = Idiom::Desktop;
    engine.environment.reduce_motion = true;
    let mut app = Headless::start(engine).expect("start the app");
    app.set_viewport(nsh_core::Size::new(Points(1440.0), Points(900.0)))
        .expect("viewport");
    app.wait_for(ready).expect("the first surface");
    app.settle();
    app
}

fn start(document: &Path, home: &Path) -> Headless {
    launch(home, Some(document), EDITOR)
}

fn shows(app: &mut Headless, selector: &str) {
    app.wait_for(selector)
        .unwrap_or_else(|why| panic!("{selector}: {why}"));
}

fn open_menu(app: &mut Headless) {
    app.press("id:title-settings").expect("the menu button");
    shows(app, "id:title-menu");
    app.settle();
}

fn menu_closes(app: &mut Headless) {
    app.wait_for_gone("id:title-menu", Duration::from_secs(5))
        .expect("the menu exit");
}

#[test]
fn the_tsx_root_drives_the_title_row() {
    let home = tempfile::tempdir().expect("a home");
    let document = home.path().join("note.md");
    std::fs::write(&document, "Original\n").expect("the document");
    let mut app = start(&document, home.path());

    for selector in [
        "id:title-row",
        "id:title-file",
        "id:title-file-name",
        "id:title-view",
        "id:title-view-glyph",
        "id:title-review",
        "id:title-menu-anchor",
        "id:title-settings",
        "label:Show agent context for note.md",
        "label:View: Edit — switch to Split",
        "label:Review",
        "label:Settings",
    ] {
        shows(&mut app, selector);
    }
    assert_eq!(app.screen().matches("id:title-dirty"), Ok(false));
    assert_eq!(app.screen().matches("id:title-menu"), Ok(false));

    app.type_text(EDITOR, "unsaved ").expect("type");
    shows(&mut app, "id:title-dirty");

    app.press("id:title-view").expect("the view switch");
    shows(&mut app, "label:View: Split — switch to Preview");
    app.press_key("ctrl+e").expect("the view shortcut");
    shows(&mut app, "label:View: Preview — switch to Edit");
    app.press_key("ctrl+e").expect("the view shortcut");
    shows(&mut app, "label:View: Edit — switch to Split");

    open_menu(&mut app);
    for id in [
        "open-folder",
        "new-file",
        "paste",
        "save",
        "save-as",
        "web",
        "fullscreen",
        "translate",
        "review-selection",
        "context",
        "settings",
        "quit",
        "divider >> nth=0",
    ] {
        shows(&mut app, &format!("id:title-menu-{id}"));
    }
    app.press_key("escape").expect("escape");
    menu_closes(&mut app);

    open_menu(&mut app);
    app.press("id:title-menu-scrim").expect("the scrim");
    menu_closes(&mut app);

    app.on_open_dialog(Vec::new()).expect("file dialogs");
    open_menu(&mut app);
    app.press_key("enter").expect("the focused first row");
    menu_closes(&mut app);
    assert!(
        !app.screen().file_requests().is_empty(),
        "opening the menu did not focus Open folder"
    );

    open_menu(&mut app);
    app.press("id:title-menu-new-file").expect("new file");
    shows(&mut app, "label:Show agent context for Untitled 1");

    open_menu(&mut app);
    app.press("id:title-menu-settings").expect("settings");
    shows(&mut app, "id:settings-page");
}

fn start_bare(home: &Path) -> Headless {
    launch(home, None, "id:welcome")
}

fn gone(app: &mut Headless, selector: &str) {
    app.wait_for_gone(selector, Duration::from_secs(5))
        .unwrap_or_else(|why| panic!("{selector}: {why}"));
}

#[test]
fn the_tsx_root_drives_the_welcome_reading_and_agent_edit_surfaces() {
    let home = tempfile::tempdir().expect("a home");
    let folder = home.path().join("notes");
    std::fs::create_dir(&folder).expect("the folder");
    std::fs::write(folder.join("note.md"), "Original\n").expect("the document");

    let mut app = start_bare(home.path());
    for id in [
        "open-folder",
        "new-file",
        "paste",
        "open-sample",
        "local-only",
    ] {
        shows(&mut app, &format!("id:welcome-{id}"));
    }
    app.on_open_dialog(vec![folder.clone()])
        .expect("file dialogs");
    app.press("id:welcome-open-folder").expect("Open folder");
    for id in ["name", "file", "find"] {
        shows(&mut app, &format!("id:workspace-home-{id}"));
    }
    app.press("id:workspace-home-file").expect("the first file");
    shows(&mut app, EDITOR);

    app.press_key("ctrl+shift+r").expect("full-screen reading");
    shows(&mut app, "label:Exit full-screen reading");
    app.press("id:reading-exit").expect("exit reading");
    gone(&mut app, "id:reading-exit");
    app.press_key("ctrl+shift+r").expect("full-screen reading");
    shows(&mut app, "label:Edit this document");
    app.press("id:reading-edit").expect("edit from reading");
    gone(&mut app, "id:reading-edit");
    shows(&mut app, "label:View: Split — switch to Preview");

    app.press_key("ctrl+shift+e").expect("the agent field");
    for id in [
        "field",
        "close",
        "bar",
        "actions",
        "tighten",
        "rewrite",
        "translate",
        "context",
        "instruction",
        "run-row",
        "run",
        "scope-hint",
    ] {
        shows(&mut app, &format!("id:agent-edit-{id}"));
    }
    app.press("id:agent-edit-context")
        .expect("the section toggle");
    shows(&mut app, "label:Surrounding section: on");
    app.press("id:agent-edit-run")
        .expect("run with no selection");
    shows(&mut app, "id:agent-edit-status");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:agent-edit-field");
    drop(app);

    let mut app = start_bare(home.path());
    for id in ["recents", "recents-title", "recent-row", "recent"] {
        shows(&mut app, &format!("id:welcome-{id} >> nth=0"));
    }
    drop(app);

    std::fs::remove_dir_all(&folder).expect("remove the folder");
    let mut app = start_bare(home.path());
    app.press("id:welcome-recent-remove-0")
        .expect("remove a missing recent");
    gone(&mut app, "id:welcome-recent-remove-0");
}

/// Lets the app's own timers run: the hold and the focus steps are timed.
fn wait(app: &mut Headless, millis: u64) {
    std::thread::sleep(Duration::from_millis(millis));
    app.settle();
}

/// One raw key transition on the focused consent card.
fn card_key(app: &mut Headless, key: &str, down: bool) {
    let id = app.screen().id("id:consent-card").expect("the card");
    let mut event = nsh_core::KeyEvent::default();
    event.key = nsh_core::element::SharedString::from(key.to_owned());
    event.modifiers = nsh_core::keymap::Modifiers {
        ctrl: true,
        ..Default::default()
    };
    let kind = if down {
        nsh_core::EventKind::KeyDown
    } else {
        nsh_core::EventKind::KeyUp
    };
    app.engine()
        .control()
        .dispatch_event(id, kind, nsh_core::EventPayload::Key(event));
    app.settle();
}

fn send_consent(app: &mut Headless) {
    shows(app, "id:consent-card");
    app.settle();
    card_key(app, "Enter", false);
    card_key(app, "Enter", true);
    wait(app, 2_000);
}

fn review_provider() -> mt_core::test_support::loopback::LoopbackEndpoint {
    use mt_core::review::{
        ClarificationPriority, ClarificationQuestion, provider::revision_question_id,
    };
    use serde_json::json;

    let questions: Vec<ClarificationQuestion> = serde_json::from_value(json!([
        {"question": "Which word?", "priority": "high", "impact": "It changes the file."},
        {"question": "Which owner?", "priority": "low", "impact": null},
    ]))
    .expect("the questions");
    assert_eq!(questions[0].priority, ClarificationPriority::High);
    let review = json!({
        "schema_version": "review-v1",
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "keep the intent",
            "relevant_context": ["a note"],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a reviewed note",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "inference",
            "text": "Alpha is vague.",
            "anchor": {"kind": "document_quote", "quote": "alpha"}
        }],
        "clarification_questions": &questions,
    });
    let group = |start: usize, old: &str, new: &str| {
        json!({
            "rationale": format!("Replace {old}."),
            "edits": [{
                "range": {"start": start, "end": start + old.len()},
                "expected_source": old,
                "replacement": new
            }]
        })
    };
    let revision = json!({
        "schema_version": "revision-v1",
        "groups": [group(0, "alpha", "one"), group(6, "beta", "two")],
        "question_coverage": [
            {
                "question_index": 0,
                "question_id": revision_question_id(0, &questions[0]),
                "status": {"kind": "represented", "change_ids": [0]}
            },
            {
                "question_index": 1,
                "question_id": revision_question_id(1, &questions[1]),
                "status": {"kind": "not_addressed"}
            }
        ]
    });
    use mt_core::test_support::loopback::{CannedResponse, serve};
    serve(2, move |count, _| {
        let reply = |object: &str, part: &str, content: String, finish: Option<&str>| {
            json!({
                "id": "chatcmpl",
                "object": object,
                "created": 1,
                "model": "review-model",
                "choices": [{
                    "index": 0,
                    part: {"role": "assistant", "content": content},
                    "finish_reason": finish
                }]
            })
            .to_string()
        };
        // A Review asks for one document, a Revision streams.
        if count == 0 {
            CannedResponse::json(reply(
                "chat.completion",
                "message",
                review.to_string(),
                Some("stop"),
            ))
        } else {
            let chunk = reply(
                "chat.completion.chunk",
                "delta",
                revision.to_string(),
                Some("stop"),
            );
            CannedResponse::sse(format!("data: {chunk}\n\ndata: [DONE]\n\n"))
        }
    })
}

#[test]
fn the_tsx_review_and_revision_fields_drive_the_keys() {
    let home = tempfile::tempdir().expect("a home");
    let document = home.path().join("plan.md");
    std::fs::write(&document, "alpha\nbeta\n").expect("the document");
    let provider = review_provider();
    let base_url = provider.base_url();
    let identity = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint")
    .credential_target();
    std::fs::create_dir(home.path().join("config")).expect("the config dir");
    std::fs::write(
        home.path().join("config/settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"review-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\n"
        ),
    )
    .expect("settings");
    lock_env();
    // SAFETY: `lock_env` is held, and no app thread of this test runs yet.
    unsafe {
        std::env::set_var("CODEX_HOME", home.path().join("codex"));
        std::env::set_var("OPENAI_API_KEY", "loopback-test-key");
    }
    let mut app = start(&document, home.path());

    app.type_text(EDITOR, "").expect("focus the editor");
    app.press_key("ctrl+enter").expect("review");
    send_consent(&mut app);
    for selector in [
        "id:review-field",
        "id:review-lens",
        "id:review-intent",
        "id:review-all-fields",
        "id:review-questions",
        "id:review-question",
        "id:review-question-line",
        "id:review-answer-input",
        "id:review-answer-submit",
        "id:review-skip",
        "id:review-legend",
        "id:review-findings-step",
        "id:review-findings-back",
        "id:review-prepare",
        "id:review-close",
    ] {
        shows(&mut app, selector);
    }
    app.press("id:review-all-fields").expect("all fields");
    shows(&mut app, "id:review-fields");

    app.type_text("id:review-answer-input", "this one")
        .expect("an answer");
    app.press("id:review-answer-submit").expect("answer");
    shows(&mut app, "Answered");
    app.press("id:review-skip").expect("skip");
    shows(&mut app, "Skipped");
    app.press_key("j").expect("next finding");
    shows(&mut app, "id:review-docked");
    app.press_key("k").expect("previous finding");
    app.press("id:review-prepare").expect("prepare");
    send_consent(&mut app);

    for selector in [
        "id:revision-field",
        "id:revision-rows",
        "id:revision-proposal",
        "id:revision-proposal-after",
        "id:revision-accept",
        "id:revision-reject",
        "id:revision-done",
        "id:revision-copy",
        "id:revision-close",
        "id:revision-keys",
        "label:Revision hunk 2",
    ] {
        shows(&mut app, selector);
    }
    app.press("id:revision-accept").expect("accept");
    shows(&mut app, "id:revision-undo");
    wait(&mut app, 300);
    app.press_key("r").expect("reject");
    shows(&mut app, "2 of 2 decided");
    app.press_key("k").expect("previous hunk");
    shows(&mut app, "label:Revision hunk 2");
    app.press_key("j").expect("next hunk");
    shows(&mut app, "label:Revision hunk 1");
    app.press("id:revision-done").expect("done");
    app.wait_for_gone("id:revision-proposal", Duration::from_secs(5))
        .expect("the proposal leaves");
}

#[test]
fn the_tsx_root_drives_the_sidebar_palette_and_context() {
    let home = tempfile::tempdir().expect("a home");
    let vault = home.path().join("vault");
    let skill = vault.join(".claude/skills/demo");
    std::fs::create_dir_all(&skill).expect("the skill");
    std::fs::create_dir_all(vault.join("docs")).expect("a folder");
    for (path, text) in [
        ("note.md", "Original\n"),
        ("other.md", "Other\n"),
        ("docs/deep.md", "Deep\n"),
        ("AGENTS.md", "# Rules\n\nKeep it small.\n"),
        (
            ".claude/skills/demo/SKILL.md",
            "---\nname: demo\ndescription: A demo.\n---\n",
        ),
        (".claude/skills/demo/guide.md", "Guide\n"),
    ] {
        std::fs::write(vault.join(path), text).expect("a file");
    }
    let mut app = start(&vault.join("note.md"), home.path());

    for selector in [
        "id:sidebar",
        "id:sidebar-panel-clip",
        "id:sidebar-panel",
        "id:sidebar-tree",
        "id:sidebar-tree-open",
        "id:sidebar-file >> nth=0",
        "id:rail-close",
        "id:sidebar-artifacts",
        "id:artifact-origin >> nth=0",
        "id:artifact-row >> nth=0",
        "label:deep.md",
    ] {
        shows(&mut app, selector);
    }

    app.press("id:sidebar-folder >> nth=0").expect("a folder");
    app.settle();
    app.press("id:sidebar-folder >> nth=0").expect("a folder");
    app.settle();
    app.press("id:artifact-skill-toggle").expect("the skill");
    shows(&mut app, "label:Collapse skill demo");

    app.press("label:other.md").expect("a tree file");
    shows(&mut app, "label:Show agent context for other.md");

    app.press_key("ctrl+b").expect("fold the sidebar");
    gone(&mut app, "id:sidebar-panel");
    shows(&mut app, "id:sidebar-strip");
    shows(&mut app, "id:rail-file-row >> nth=0");
    app.press_key("ctrl+b").expect("unfold the sidebar");
    shows(&mut app, "id:sidebar-panel");

    app.press_key("ctrl+p").expect("the palette");
    shows(&mut app, "id:palette-line");
    app.type_text("id:palette-input", "zzz").expect("a query");
    shows(&mut app, "id:palette-notice");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:palette");
    app.press_key("ctrl+p").expect("the palette");
    app.type_text("id:palette-input", "deep").expect("a query");
    shows(&mut app, "id:palette-row");
    app.press_key("down").expect("step");
    app.press_key("enter").expect("open the row");
    gone(&mut app, "id:palette");
    shows(&mut app, "label:Show agent context for deep.md");

    app.press("label:other.md")
        .expect("a file beside AGENTS.md");
    shows(&mut app, "label:Show agent context for other.md");
    app.press("id:title-file").expect("the context field");
    for selector in [
        "id:context-field",
        "id:context-source-0",
        "id:context-include-0",
        "id:context-review",
        "id:context-refresh",
        "id:context-close",
    ] {
        shows(&mut app, selector);
    }
    app.press("label:Show the text of AGENTS.md")
        .expect("the source text");
    shows(&mut app, "id:context-open-0");
    app.press("id:context-close").expect("close");
    gone(&mut app, "id:context-field");
}

#[test]
fn the_tsx_root_drives_settings_notices_and_the_guard() {
    let home = tempfile::tempdir().expect("a home");
    let document = home.path().join("note.md");
    std::fs::write(&document, "Original\n").expect("the document");
    let mut app = start(&document, home.path());

    app.press_key("ctrl+,").expect("the settings shortcut");
    for id in [
        "settings-close",
        "settings-provider-best",
        "settings-base-url",
        "settings-model",
        "api-key",
        "settings-credential-session",
        "settings-target-language",
        "settings-language-chinese",
        "settings-theme-dark",
        "usage-toggle",
        "usage-clear",
    ] {
        shows(&mut app, &format!("id:{id}"));
    }
    app.press("id:settings-provider-anthropic")
        .expect("a provider");
    app.type_text("id:api-key", "test-key").expect("a key");
    app.press("id:settings-credential-session")
        .expect("a session key");
    shows(&mut app, "Key saved for this session only");
    app.press("id:settings-credential-remove")
        .expect("remove the key");
    gone(&mut app, "id:settings-credential-remove");
    shows(&mut app, "id:status-undo");
    app.press("id:usage-inspect").expect("the usage details");
    shows(&mut app, "Hide details");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:settings-close");

    app.type_text(EDITOR, "unsaved ").expect("type");
    app.press_key("ctrl+w").expect("close the tab");
    for id in ["guard-save", "guard-dont-save", "guard-cancel"] {
        shows(&mut app, &format!("id:{id}"));
    }
    app.settle();
    app.press_key("enter").expect("the selected Cancel");
    gone(&mut app, "id:guard-card");
    app.press_key("ctrl+w").expect("close the tab");
    shows(&mut app, "id:guard-cancel");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:guard-card");

    std::fs::write(&document, "Changed elsewhere\n").expect("an external change");
    shows(&mut app, "id:conflict-keep-mine");
    for id in ["conflict-use-disk", "conflict-save-as"] {
        shows(&mut app, &format!("id:{id}"));
    }
    app.press("id:conflict-compare >> nth=0")
        .expect("the comparison");
    shows(&mut app, "id:conflict-next");
    shows(&mut app, "Difference 1 of 1");
    app.press_key("escape").expect("escape");
    gone(&mut app, "id:conflict-next");
    app.press("id:conflict-keep-mine").expect("keep mine");
    shows(&mut app, "id:guard-overwrite");
    app.press("id:guard-overwrite").expect("overwrite");
    gone(&mut app, "id:conflict-keep-mine");
}
