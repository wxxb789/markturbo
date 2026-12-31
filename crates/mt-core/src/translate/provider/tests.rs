use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use crate::model::{ConsentDecision, ConsentError};
use crate::test_support::credentials::FakeCredentialStore;
use crate::test_support::loopback::LoopbackRequest;

use super::*;

const SESSION_SECRET: &str = "sentinel-session-credential";

fn empty_vault() -> CredentialVault {
    CredentialVault::with_store(Arc::new(FakeCredentialStore::default()))
}

fn settings(provider: Provider, base_url: String) -> SettingsData {
    let mut settings = SettingsData::default();
    settings.model_provider = provider.key().into();
    settings.model_name = "translation-test-model".into();
    settings.model_base_url = base_url;
    settings
}

fn session_prepared(
    provider: Provider,
    base_url: String,
) -> (PreparedTranslation, CredentialVault) {
    let settings = settings(provider, base_url);
    let endpoint = EndpointIdentity::parse(provider, Some(&settings.model_base_url)).unwrap();
    let vault = empty_vault();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            SESSION_SECRET.into(),
        )
        .unwrap();
    let prepared = PreparedTranslation::from_settings(&settings, &vault).unwrap();
    (prepared, vault)
}

fn authorized_service(
    prepared: PreparedTranslation,
    scope: OutboundScope,
) -> Arc<dyn TranslationService> {
    let disclosure = prepared.disclosure(scope);
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    let authorization = prepared.authorize(&disclosure, &mut consent).unwrap();
    prepared.into_service(&disclosure, authorization).unwrap()
}

#[test]
fn cancelled_consent_cannot_authorize_a_document_service() {
    let (prepared, _vault) =
        session_prepared(Provider::OpenAiChat, "http://127.0.0.1:1/v1/".into());
    let disclosure = prepared.disclosure(OutboundScope::selection(5));
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Cancel);

    let error = prepared.authorize(&disclosure, &mut consent).unwrap_err();

    assert!(matches!(
        error,
        TranslationError::ConsentRejected {
            reason: ConsentError::Cancelled,
            ..
        }
    ));
    let diagnostic = format!("{error:?} {error}");
    assert!(diagnostic.contains(Provider::OpenAiChat.label()));
    assert!(diagnostic.contains(prepared.endpoint().base_url()));
    assert!(!diagnostic.contains(SESSION_SECRET));
}

#[test]
fn mismatched_consent_is_consumed_without_authorizing_a_service() {
    let (prepared, _vault) =
        session_prepared(Provider::OpenAiChat, "http://127.0.0.1:1/v1/".into());
    let approved = prepared.disclosure(OutboundScope::selection(5));
    let requested = prepared.disclosure(OutboundScope::selection(5));
    let mut consent = ConsentCapability::from_decision(&approved, ConsentDecision::Approve);

    let mismatch = prepared.authorize(&requested, &mut consent).unwrap_err();
    assert!(matches!(
        mismatch,
        TranslationError::ConsentRejected {
            reason: ConsentError::Mismatch,
            ..
        }
    ));
    let consumed = prepared.authorize(&approved, &mut consent).unwrap_err();
    assert!(matches!(
        consumed,
        TranslationError::ConsentRejected {
            reason: ConsentError::Consumed,
            ..
        }
    ));
}

fn one_shot_server(
    status: &str,
    response_headers: Vec<(String, String)>,
    body: &str,
) -> (
    String,
    Receiver<LoopbackRequest>,
    crate::test_support::loopback::LoopGuard,
) {
    crate::test_support::loopback::serve_once(
        crate::test_support::loopback::CannedResponse::status(status, response_headers, body),
    )
    .into_parts()
}

#[test]
fn custom_endpoint_does_not_receive_an_ambient_vendor_credential() {
    let settings = settings(Provider::OpenAiChat, "https://gateway.example/v1/".into());
    let vault = empty_vault();
    let mut environment_reads = 0;

    let error = PreparedTranslation::from_settings_using_environment(&settings, &vault, |_| {
        environment_reads += 1;
        Some("sentinel-environment-key".into())
    })
    .expect_err("an ambient vendor key is bound to the vendor default");

    assert_eq!(environment_reads, 0);
    assert!(matches!(error, TranslationError::MissingCredential { .. }));
    assert!(!error.to_string().contains("sentinel-environment-key"));
    assert!(!format!("{error:?}").contains("sentinel-environment-key"));
}

#[test]
fn errors_and_debug_output_exclude_credentials_and_request_or_response_bodies() {
    let response_body = "sentinel-provider-error-body";
    let request_body = "sentinel-private-document-body";
    let (base_url, requests, _loop_guard) =
        one_shot_server("401 Unauthorized", Vec::new(), response_body);
    let (prepared, _vault) = session_prepared(Provider::OpenAiChat, base_url);
    let endpoint = prepared.endpoint().base_url().to_owned();
    let service = authorized_service(
        prepared,
        OutboundScope::selection(request_body.len() as u64),
    );

    let error = service
        .translate(&[request_body.into()], "fr")
        .expect_err("the provider rejected authentication");
    requests.recv_timeout(Duration::from_secs(10)).unwrap();

    for diagnostic in [error.to_string(), format!("{error:?}")] {
        assert!(diagnostic.contains(Provider::OpenAiChat.label()));
        assert!(diagnostic.contains(&endpoint));
        assert!(!diagnostic.contains(SESSION_SECRET));
        assert!(!diagnostic.contains(request_body));
        assert!(!diagnostic.contains(response_body));
    }
}
