//! A result computed for an old source must not land after Save As, even when
//! the text and revision match: Save As closes the originating tab and opens
//! the saved copy under a new tab id, the source identity the in-flight work
//! was bound to.

use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};

use mt_core::test_support::loopback::{CannedResponse, serve};

mod support;

const TIMEOUT: Duration = Duration::from_secs(20);

#[test]
fn a_translation_result_does_not_land_after_save_as() {
    let fixture = support::AppFixture::new();
    let (release_response, response_ready) = std::sync::mpsc::channel();
    let provider = serve(1, move |_, _| {
        response_ready
            .recv_timeout(Duration::from_secs(30))
            .expect("release the response after Save As");
        CannedResponse::json(
            serde_json::json!({
                "id": "chatcmpl-translation",
                "object": "chat.completion",
                "model": "translation-model",
                "choices": [{
                    "index": 0,
                    "message": {"role": "assistant", "content": "[\"你好\"]"},
                    "finish_reason": "stop"
                }]
            })
            .to_string(),
        )
    });
    let base_url = provider.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    let saved_as = dir.path().join("saved-as.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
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
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);

    let deadline = Instant::now() + TIMEOUT;
    loop {
        match provider.requests().try_recv() {
            Ok(_) => break,
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                panic!("the loopback fake exited before the translation request left")
            }
        }
        assert!(
            Instant::now() < deadline,
            "the translation request never left: {:?}",
            app.screen().texts()
        );
        app.next_change(Duration::from_millis(25)).expect("settle");
    }

    // Save As while the request is out: the buffer and its text are unchanged,
    // only the tab identity moves.
    app.on_pick_save_path(Some(saved_as.clone()))
        .expect("pick the Save As destination");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-save-as").expect("Save As");
    app.wait_for("text:saved-as.md").expect("the tab moved");
    support::wait_for_file(
        &mut app,
        &saved_as,
        |text| text == "# Hello\n",
        "Save As never wrote the unchanged buffer",
        TIMEOUT,
    );

    release_response.send(()).expect("release the response");

    app.wait_for_within(
        "text:Model request cancelled because the document closed",
        TIMEOUT,
    )
    .expect("the old answer is refused");
    assert!(
        app.screen()
            .matches("id:source-editor >> text:# Hello")
            .expect("selector"),
        "the late translation must not land: {:?}",
        app.screen().texts()
    );
    assert!(!app.shows("你好"), "the old answer landed");
    assert_eq!(
        std::fs::read_to_string(&saved_as).expect("read the saved file"),
        "# Hello\n"
    );
}
