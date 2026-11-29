//! An integration test's app never reaches the platform's secure store: a key
//! stored through Settings lands in the test build's in-memory store. A test
//! build is refused by the shipped binary's start gate.

mod support;

/// The start gate refuses a `test-vault` build: the copy `cargo test` leaves
/// in `target/<profile>/` keeps keys in memory only, and must never pass for
/// the shipped app.
#[test]
fn the_binary_refuses_the_test_vault_feature() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_markturbo"))
        .output()
        .expect("run the built app");
    assert_eq!(output.status.code(), Some(2), "the gate exits 2");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("no secure credential store"),
        "the gate names the test vault: {stderr}"
    );
}

#[test]
fn a_key_stored_through_settings_lands_in_the_test_store() {
    let fixture = support::AppFixture::new();
    let base_url = "http://127.0.0.1:9/v1";
    // A custom endpoint with no environment identity: the status comes from
    // the store alone.
    std::fs::write(
        fixture.config().join("settings.toml"),
        format!("model-provider = \"openai-chat\"\nmodel-base-url = \"{base_url}\"\n"),
    )
    .expect("write settings");
    let target = mt_core::model::EndpointIdentity::parse(
        mt_core::model::Provider::OpenAiChat,
        Some(base_url),
    )
    .expect("endpoint")
    .credential_target()
    .to_string();
    assert_eq!(mt_app::test_vault::stored(&target), None);

    let mut app = fixture.start();
    app.wait_for("id:shell").expect("shell");
    app.press("id:title-settings").expect("open the menu");
    app.press("id:title-menu-settings").expect("open settings");
    app.wait_for("id:api-key").expect("credential field");
    app.type_text("id:api-key", "synthetic-vault-key")
        .expect("type a key");
    app.press("text:Store securely").expect("store securely");
    app.wait_for("text:Key stored securely.")
        .expect("the store reports success");

    assert_eq!(
        mt_app::test_vault::stored(&target).as_deref(),
        Some("synthetic-vault-key"),
        "the key went somewhere other than the test store"
    );
}
