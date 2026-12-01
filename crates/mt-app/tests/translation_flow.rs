//! Translation must remain reachable, disclose its outbound scope, and apply
//! only to the source revision it was prepared from, including during Quit.

use std::sync::mpsc;
use std::time::Duration;

use mt_core::test_support::loopback::{CannedResponse, serve};

mod support;

#[test]
fn translation_requires_consent_and_quit_saves_updates_received_during_its_dialog() {
    let fixture = support::AppFixture::new();
    let (release_response, response_ready) = mpsc::channel();
    let provider = serve(2, move |index, _| {
        let content = if index == 1 {
            response_ready
                .recv_timeout(Duration::from_secs(20))
                .expect("release response during Quit");
            "[\"你好，再见\"]"
        } else {
            "[\"你好\"]"
        };
        CannedResponse::json(translation_body(content))
    });
    let base_url = provider.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    let other = dir.path().join("other.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    std::fs::write(&other, "# Other\n").expect("write other fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target().to_string();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");

    let mut app = fixture.start_with(support::Start::new().open(&document));
    app.set_viewport(nsh_core::Size::new(
        nsh_engine::Points(1280.0),
        nsh_engine::Points(800.0),
    ))
    .expect("wide viewport");
    app.wait_for("label:Markdown source")
        .expect("source editor");

    // Translation's consent is the same in-app hold-to-send card as Review
    // and Revision: it discloses the outbound request and authorizes nothing
    // until the hold completes.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    app.wait_for_within(
        "text:/^Translated 1 segments into zh\\./",
        Duration::from_secs(20),
    )
    .expect("translation status");
    assert!(
        app.shows("# 你好"),
        "translation not shown: {:?}",
        app.screen().texts()
    );

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-save").expect("save translation");
    support::wait_for_file(
        &mut app,
        &document,
        |text| text.contains("你好"),
        "the saved document carries the translation",
        Duration::from_secs(20),
    );

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start another translation");
    app.wait_for("id:consent-card")
        .expect("the second translation's disclosure");
    support::hold_send(&mut app);
    app.wait_for("text:Waiting for model request approval…")
        .expect("second translation is pending");
    // Open another document and dirty it: the pending translation must land on
    // the revision it was prepared from, not on whatever is active.
    app.press_key("mod+p").expect("open the file palette");
    app.wait_for("id:palette-input").expect("the palette input");
    app.type_text("id:palette-input", "other")
        .expect("filter to other.md");
    app.press("id:palette-row").expect("open another tab");
    app.wait_for("text:# Other").expect("other document");
    app.type_text("label:Markdown source", "\nUnsaved edit.")
        .expect("dirty the other tab");
    // Return by the row's own label, and prove the target is the active tab:
    // the title row reads its file name and the editor holds its text, so a
    // later landing can only be the revision the translation was prepared
    // from.
    app.press("label:plan.md")
        .expect("return to the translation target");
    app.wait_for("label:Markdown source")
        .expect("translation target editor");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("the translation target is the active tab");
    app.wait_for("id:source-editor >> text:/你好/")
        .expect("the active editor holds the translation target's text");

    // A dirty untitled draft is what makes Quit's Save wait on a Save As
    // picker; the test holds that picker open while the translation
    // returns, so the tab turns dirty after the save began.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-new-file").expect("new draft");
    app.wait_for("label:Markdown source")
        .expect("the draft editor");
    app.type_text("label:Markdown source", "Quit draft")
        .expect("edit the draft");
    app.wait_for("id:title-dirty")
        .expect("the draft's dirty mark");
    app.press("label:plan.md")
        .expect("return to the translation target");
    app.wait_for("id:title-file >> text:plan.md")
        .expect("plan.md is active again");

    let draft_destination = dir.path().join("quit-draft.md");
    let save_gate = dir.path().join("release-save");
    fixture.set_var("MARKTURBO_TEST_SAVE_GATE", &save_gate);
    app.on_pick_save_path(Some(draft_destination.clone()))
        .expect("register the draft's destination");

    // Quit: the in-app guard takes the decision, its Save saves the named
    // tab and then asks the draft's Save As, parking before the answer is
    // read.
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-quit").expect("request quit");
    app.wait_for("text:Quit without saving?")
        .expect("Quit must await a decision");
    app.press("id:guard-save")
        .expect("start saving the dirty tabs");

    // The draft's Save As reached the platform and holds before reading its
    // answer: the translation returns while the answer is still pending
    // (contract amendment 13).
    app.wait_until(
        "the draft's Save As picker to be asked",
        Duration::from_secs(10),
        |screen| {
            screen
                .file_requests()
                .iter()
                .any(|request| matches!(request, nsh_core::file_dialog::FileRequest::SaveDialog(_)))
        },
    )
    .expect("the Save As reached its picker before the translation returns");
    support::wait_for_marker(
        &mut app,
        "the Save As to hold before its answer",
        Duration::from_secs(10),
        |_| mt_app::test_vault::save_gate_reached(),
    );

    release_response.send(()).expect("release translation");
    app.wait_for_within("text:# 你好，再见", Duration::from_secs(20))
        .expect("the translation applies while the Save As waits");
    assert!(
        app.screen()
            .matches("id:guard-card")
            .expect("guard selector"),
        "Quit must still be pending while the Save As picker waits"
    );
    assert!(
        !draft_destination.exists(),
        "the save must not have read the picker's answer yet"
    );
    std::fs::write(&save_gate, "go").expect("release the Save As picker");

    support::wait_for_file(
        &mut app,
        &document,
        |text| text.contains("你好，再见"),
        "Quit saves the translation it received",
        Duration::from_secs(20),
    );
    support::wait_for_file(
        &mut app,
        &other,
        |text| text.contains("Unsaved edit."),
        "Quit saves the other dirty tab",
        Duration::from_secs(20),
    );
    // The tab that turned dirty during the Save As is guarded and saved too
    // (contract amendment 13).
    support::wait_for_file(
        &mut app,
        &draft_destination,
        |text| text == "Quit draft",
        "Quit saves the draft whose Save As was pending",
        Duration::from_secs(20),
    );
    drop(app);
    fixture.remove_var("MARKTURBO_TEST_SAVE_GATE");
}

fn translation_body(content: &str) -> String {
    serde_json::json!({
        "id": "chatcmpl-translation",
        "object": "chat.completion",
        "model": "translation-model",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": "stop"
        }]
    })
    .to_string()
}
