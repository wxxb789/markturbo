//! Translation is non-destructive: the bilingual pane carries the translated
//! reading view, the source buffer stays byte-identical and clean, Save writes
//! the original bytes, and a second pass serves from the local block cache.

use std::time::Duration;

use mt_core::test_support::loopback::{CannedResponse, serve};

mod support;

#[test]
fn translation_never_overwrites_the_document_and_reruns_from_cache() {
    let fixture = support::AppFixture::new();
    let provider = serve(1, |_, _| {
        CannedResponse::json(translation_body("[\"你好\"]"))
    });
    let base_url = provider.base_url();

    let dir = tempfile::tempdir().expect("temp dir");
    let document = dir.path().join("plan.md");
    std::fs::write(&document, "# Hello\n").expect("write fixture");
    configure_translation(&fixture, &document, base_url);

    let mut app = fixture.start_with(support::Start::new().open(&document));
    app.wait_for("label:Markdown source")
        .expect("source editor");

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("start translation");
    app.wait_for("id:consent-card")
        .expect("translation disclosure");
    support::hold_send(&mut app);
    app.wait_for_within(
        "id:bilingual-right-block-0 >> text:你好",
        Duration::from_secs(20),
    )
    .expect("the translated reading pane");
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some("# Hello\n"),
        "translation overwrote the source buffer"
    );
    assert!(
        !app.screen().matches("id:title-dirty").expect("dirty mark"),
        "translation dirtied the source tab"
    );

    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-save").expect("save");
    support::wait_for_file(
        &mut app,
        &document,
        |text| text == "# Hello\n",
        "Save wrote the untranslated source",
        Duration::from_secs(20),
    );
    assert_eq!(
        std::fs::read_to_string(&document).expect("read the saved file"),
        "# Hello\n",
        "the saved file carries the translation"
    );

    provider
        .requests()
        .recv_timeout(Duration::from_secs(5))
        .expect("the first translation reached the provider");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-translate")
        .expect("translate again");
    app.wait_for("id:bilingual-status >> text:Served from the local cache.")
        .expect("the second pass served from the cache");
    assert!(
        !app.screen().matches("id:consent-card").expect("consent"),
        "a cached pass opened consent"
    );
    assert!(
        !app.screen().matches("id:bilingual-heat").expect("heat"),
        "a cached pass emitted light"
    );
    assert_eq!(
        app.screen()
            .input_text("label:Markdown source")
            .expect("read the buffer"),
        Some("# Hello\n"),
        "the cached pass changed the source"
    );
}

fn configure_translation(
    fixture: &support::AppFixture,
    document: &std::path::Path,
    base_url: &str,
) {
    std::fs::write(document, "# Hello\n").expect("write fixture");
    let endpoint = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint");
    let identity = endpoint.credential_target();
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!(
            "model-provider = \"openai-chat\"\nmodel-name = \"translation-model\"\nmodel-base-url = \"{base_url}\"\nmodel-environment-key-identity = \"{identity}\"\ntranslate-to = \"zh\"\n"
        ),
    )
    .expect("write settings");
    fixture.set_var("OPENAI_API_KEY", "loopback-test-key");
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
        }],
        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}
    })
    .to_string()
}
