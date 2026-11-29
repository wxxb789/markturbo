#![cfg(feature = "model-transport")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use mt_core::credentials::CredentialVault;
use mt_core::model::{ConsentCapability, ConsentDecision, EndpointIdentity, Provider};
use mt_core::settings::SettingsData;
use mt_core::test_support::credentials::FakeCredentialStore;
use mt_core::test_support::loopback::{CannedResponse, LoopbackEndpoint, serve};
use mt_core::translate::provider::PreparedTranslation;
use mt_core::translate::{Scope, TranslationRequest};

fn local_model_server(requests: usize) -> LoopbackEndpoint {
    let body = r#"{"choices":[{"message":{"role":"assistant","content":"[\"bonjour\"]"}}]}"#;
    serve(requests, move |_, _| CannedResponse::json(body))
}

fn run_authorized_request(settings: &SettingsData, vault: &CredentialVault) {
    let document = mt_core::Document::new(None, "hello".into());
    let request = TranslationRequest::prepare(&document, &Scope::Document);
    let prepared = PreparedTranslation::from_settings(settings, vault)
        .expect("the local translation is prepared");
    let prepared = prepared.bind_request(request);
    let mut consent =
        ConsentCapability::from_decision(prepared.disclosure(), ConsentDecision::Approve);
    let authorization = prepared
        .authorize(&mut consent)
        .expect("the measurement request is authorized once");
    prepared
        .execute(authorization, "fr")
        .expect("the local request succeeds");
}

#[test]
#[ignore = "Goal 04 model first-use measurement; run through mt.py probe"]
fn first_model_transport_use_cost() {
    let server = local_model_server(2);
    let mut settings = SettingsData::default();
    settings.model_provider = Provider::OpenAiChat.key().into();
    settings.model_base_url = server.base_url().to_owned();
    settings.model_name = "measurement-model".into();
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&settings.model_base_url))
        .expect("the loopback endpoint is valid");
    let vault = CredentialVault::with_store(Arc::new(FakeCredentialStore::default()));
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "measurement-placeholder".into(),
        )
        .expect("the measurement credential stays in session memory");

    let started = Instant::now();
    run_authorized_request(&settings, &vault);
    let first = started.elapsed();

    let started = Instant::now();
    run_authorized_request(&settings, &vault);
    let subsequent = started.elapsed();

    eprintln!("model first {first:?} subsequent {subsequent:?}");
}

#[test]
fn first_request_receives_a_response() {
    let server = local_model_server(1);
    let mut settings = SettingsData::default();
    settings.model_provider = Provider::OpenAiChat.key().into();
    settings.model_base_url = server.base_url().to_owned();
    settings.model_name = "measurement-model".into();
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&settings.model_base_url))
        .expect("the loopback endpoint is valid");
    let vault = CredentialVault::with_store(Arc::new(FakeCredentialStore::default()));
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "measurement-placeholder".into(),
        )
        .expect("the measurement credential stays in session memory");

    run_authorized_request(&settings, &vault);
    assert!(
        server
            .requests()
            .recv_timeout(Duration::from_secs(2))
            .is_ok(),
        "the fake received the first request"
    );
}
