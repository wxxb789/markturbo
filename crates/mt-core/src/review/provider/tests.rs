use std::sync::Arc;
#[cfg(feature = "model-transport")]
use std::sync::atomic::AtomicBool;
#[cfg(feature = "model-transport")]
use std::sync::mpsc::Receiver;
#[cfg(feature = "model-transport")]
use std::time::Duration;

use super::framing::build_document_user_payload;
use super::*;
use crate::credentials::CredentialVault;
#[cfg(feature = "model-transport")]
use crate::model::ConsentCapability;
use crate::model::{EndpointIdentity, ModelCallError, Provider};
use crate::review as doc_review;
use crate::test_support::credentials::FakeCredentialStore;
#[cfg(feature = "model-transport")]
use crate::test_support::loopback::LoopbackRequest;

fn empty_store() -> Arc<FakeCredentialStore> {
    Arc::new(FakeCredentialStore::default())
}

fn settings(provider: Provider, base_url: &str) -> SettingsData {
    let mut settings = SettingsData::default();
    settings.model_provider = provider.key().to_owned();
    settings.model_name = "review-test-model".to_owned();
    settings.model_base_url = base_url.to_owned();
    settings
}

#[cfg(feature = "model-transport")]
fn sse_revision_response(provider: Provider, response: &str) -> Vec<u8> {
    let midpoint = response
        .char_indices()
        .nth(response.chars().count() / 2)
        .map_or(response.len(), |(index, _)| index);
    let (first, second) = response.split_at(midpoint);
    let mut events = String::new();
    let mut push_event = |event: Option<&str>, data: serde_json::Value| {
        if let Some(event) = event {
            events.push_str("event: ");
            events.push_str(event);
            events.push('\n');
        }
        events.push_str("data: ");
        events.push_str(&data.to_string());
        events.push_str("\n\n");
    };
    match provider {
        Provider::OpenAiChat => {
            push_event(
                None,
                serde_json::json!({
                    "id": "chatcmpl-revision",
                    "object": "chat.completion.chunk",
                    "model": "review-response-model",
                    "choices": [{"index": 0, "delta": {"role": "assistant", "content": first}, "finish_reason": null}]
                }),
            );
            push_event(
                None,
                serde_json::json!({
                    "id": "chatcmpl-revision",
                    "object": "chat.completion.chunk",
                    "model": "review-response-model",
                    "choices": [{"index": 0, "delta": {"content": second}, "finish_reason": null}]
                }),
            );
            events.push_str("data: [DONE]\n\n");
        }
        Provider::OpenAiResponses => {
            push_event(
                Some("response.output_text.delta"),
                serde_json::json!({
                    "type": "response.output_text.delta",
                    "delta": first,
                    "output_index": 0,
                    "content_index": 0
                }),
            );
            push_event(
                Some("response.output_text.delta"),
                serde_json::json!({
                    "type": "response.output_text.delta",
                    "delta": second,
                    "output_index": 0,
                    "content_index": 0
                }),
            );
            push_event(
                Some("response.completed"),
                serde_json::json!({
                    "type": "response.completed",
                    "response": {
                        "id": "resp-revision",
                        "object": "response",
                        "status": "completed",
                        "model": "review-response-model",
                        "output": []
                    }
                }),
            );
        }
        Provider::AnthropicMessages => {
            push_event(
                Some("message_start"),
                serde_json::json!({
                    "type": "message_start",
                    "message": {"id": "msg-revision", "type": "message", "role": "assistant", "model": "review-response-model", "content": [], "stop_reason": null, "stop_sequence": null, "usage": {}}
                }),
            );
            push_event(
                Some("content_block_start"),
                serde_json::json!({
                    "type": "content_block_start",
                    "index": 0,
                    "content_block": {"type": "text", "text": ""}
                }),
            );
            for chunk in [first, second] {
                push_event(
                    Some("content_block_delta"),
                    serde_json::json!({
                        "type": "content_block_delta",
                        "index": 0,
                        "delta": {"type": "text_delta", "text": chunk}
                    }),
                );
            }
            push_event(
                Some("content_block_stop"),
                serde_json::json!({"type": "content_block_stop", "index": 0}),
            );
            push_event(
                Some("message_delta"),
                serde_json::json!({"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}, "usage": {"output_tokens": 1}}),
            );
            push_event(
                Some("message_stop"),
                serde_json::json!({"type": "message_stop"}),
            );
        }
    }
    events.into_bytes()
}

#[cfg(feature = "model-transport")]
fn one_shot_server(
    provider: Provider,
    response: String,
) -> (
    String,
    Receiver<LoopbackRequest>,
    crate::test_support::loopback::LoopGuard,
) {
    crate::test_support::loopback::serve(1, move |_, request| {
        provider_review_response(provider, request, &response)
    })
    .into_parts()
}

/// The provider's wire envelope for one canned Review or Revision text.
#[cfg(feature = "model-transport")]
fn provider_review_response(
    provider: Provider,
    request: &LoopbackRequest,
    response: &str,
) -> crate::test_support::loopback::CannedResponse {
    let streaming = serde_json::from_slice::<serde_json::Value>(&request.body)
        .ok()
        .and_then(|value| value.get("stream").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    if streaming {
        return crate::test_support::loopback::CannedResponse::sse(sse_revision_response(
            provider, response,
        ));
    }
    let body = serde_json::to_vec(&match provider {
        Provider::OpenAiChat => serde_json::json!({
            "id": "chatcmpl-review",
            "model": "review-response-model",
            "choices": [{"index": 0, "message": {"role": "assistant", "content": response}, "finish_reason": "stop"}],
        }),
        Provider::OpenAiResponses => serde_json::json!({
            "id": "resp-review",
            "object": "response",
            "status": "completed",
            "model": "review-response-model",
            "output": [{"type": "message", "id": "msg-review", "role": "assistant", "content": [{"type": "output_text", "text": response, "annotations": []}]}],
        }),
        Provider::AnthropicMessages => serde_json::json!({
            "id": "msg-review",
            "type": "message",
            "role": "assistant",
            "model": "review-response-model",
            "content": [{"type": "text", "text": response}],
            "stop_reason": "end_turn",
        }),
    })
    .unwrap();
    crate::test_support::loopback::CannedResponse::json(body)
}

#[cfg(feature = "model-transport")]
fn revision_fixture() -> (
    doc_review::ReviewRequest,
    doc_review::ReviewModelOutput,
    RevisionAnswers,
) {
    let source = "---\ntitle: old\n---\n# Plan\nold body\n";
    let request = doc_review::ReviewRequest::new(
        doc_review::ArtifactLens::Plan,
        doc_review::ReviewScope::Document,
        doc_review::ReviewSource::document_at(source, "C:\\workspace-only-sentinel\\plan.md"),
        doc_review::SourceSnapshot::new(7, 3),
    )
    .unwrap();
    let output = doc_review::ReviewModelOutput {
        schema_version: doc_review::REVIEW_SCHEMA_VERSION.to_owned(),
        scope: request.scope,
        understood_intent: doc_review::ReviewSections {
            stated_goal: "make the plan executable".into(),
            relevant_context: vec!["review-context-sentinel".into()],
            constraints: vec!["preserve the existing plan intent".into()],
            non_goals: Vec::new(),
            expected_deliverable: "a clearer plan".into(),
            success_evidence: vec!["the accepted plan is locally inspectable".into()],
            inferred_assumptions: Vec::new(),
            unresolved_decisions: Vec::new(),
        },
        findings: Vec::new(),
        clarification_questions: vec![
            doc_review::ClarificationQuestion::new(
                "Which title should the plan use?",
                doc_review::ClarificationPriority::High,
            ),
            doc_review::ClarificationQuestion::new(
                "Should the plan include a rollout section?",
                doc_review::ClarificationPriority::Medium,
            ),
            doc_review::ClarificationQuestion::new(
                "Which owner is responsible for the first step?",
                doc_review::ClarificationPriority::Low,
            ),
        ],
    };
    let answers = RevisionAnswers::new(vec![
        RevisionAnswer::answered("Change the plan title to new."),
        RevisionAnswer::intentionally_unspecified(),
        RevisionAnswer::unanswered(),
    ])
    .unwrap();
    (request, output, answers)
}

#[test]
fn no_provider_and_missing_credential_diagnostics_never_include_credentials_or_source() {
    let vault = CredentialVault::with_store(empty_store());
    let settings = settings(Provider::OpenAiChat, "http://127.0.0.1:1/v1/");
    let error = PreparedReview::from_settings_using_environment(&settings, &vault, |_| None)
        .expect_err("missing provider credential");
    let diagnostic = format!("{error:?} {error}");
    assert!(diagnostic.contains("OpenAI Chat Completions"));
    assert!(!diagnostic.contains("secret"));
    assert!(!diagnostic.contains("source text"));

    let error =
        PreparedReview::from_settings_using_environment(&SettingsData::default(), &vault, |_| None)
            .expect_err("no provider credential");
    assert!(matches!(error, ReviewError::NoAvailableCredential));

    let error = ReviewError::Call {
        provider: Provider::OpenAiChat,
        endpoint: EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:1/v1/"))
            .unwrap(),
        error: ModelCallError::RequestFailed {
            hint: "the endpoint rejected the request",
        },
    };
    assert!(!format!("{error:?}").contains("request body"));
}

#[test]
fn metadata_debug_is_content_free() {
    let metadata = ReviewMetadata::from_response(
        Provider::OpenAiResponses,
        "review-test-model",
        "review-test-model-2026-09-07",
    )
    .unwrap();
    let debug = format!("{metadata:?}");
    assert!(debug.contains("review-v1"));
    assert!(!debug.contains("document body"));
    let encoded = serde_json::to_string(&metadata).unwrap();
    let decoded: ReviewMetadata = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.response_model(), "review-test-model-2026-09-07");
    for valid in [
        "gpt-5.6-terra",
        "llama3.2:latest",
        "meta-llama/Llama-3.3-70B-Instruct",
    ] {
        assert!(
            ReviewMetadata::from_response(Provider::OpenAiResponses, "requested", valid).is_ok()
        );
    }
    assert!(ReviewMetadata::from_response(Provider::OpenAiResponses, "requested", " \n").is_err());
    for unsafe_identifier in [
        "https://provider.invalid/model",
        "file:///C:/private/model",
        "/private/model",
        "C:\\private\\model",
        "\\\\server\\share\\model",
        "sk-abcdefghijklmnopqrstuvwxyz1234567890",
        "sk_abcdefghijklmnopqrstuvwxyz1234567890",
        "gsk_abcdefghijklmnopqrstuvwxyz1234567890",
        "xai-abcdefghijklmnopqrstuvwxyz1234567890",
        "hf_abcdefghijklmnopqrstuvwxyz1234567890",
        "ghp_abcdefghijklmnopqrstuvwxyz1234567890",
        "github_pat_abcdefghijklmnopqrstuvwxyz1234567890",
        "glpat-abcdefghijklmnopqrstuvwxyz1234567890",
        "glpat_abcdefghijklmnopqrstuvwxyz1234567890",
        "bearer-abcdefghijklmnopqrstuvwxyz1234567890",
        "bearer_abcdefghijklmnopqrstuvwxyz1234567890",
        "AIzaabcdefghijklmnopqrstuvwxyz1234567890",
        "AKIAABCDEFGHIJKLMNOPQRSTUVWXYZ1234",
        "meta-llama//Llama-3.3",
        "meta-llama/../private",
        "meta-llama/",
    ] {
        assert!(
            ReviewMetadata::from_response(
                Provider::OpenAiResponses,
                "requested",
                unsafe_identifier,
            )
            .is_err()
        );
        let mut wire: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        wire["response_model"] = serde_json::json!(unsafe_identifier);
        assert!(serde_json::from_value::<ReviewMetadata>(wire).is_err());

        assert!(
            ReviewMetadata::from_response(
                Provider::OpenAiResponses,
                unsafe_identifier,
                "gpt-5.6-terra",
            )
            .is_err()
        );
        let mut wire: serde_json::Value = serde_json::from_str(&encoded).unwrap();
        wire["requested_model"] = serde_json::json!(unsafe_identifier);
        assert!(serde_json::from_value::<ReviewMetadata>(wire).is_err());
    }
}

#[test]
fn document_payload_never_serializes_an_unconsented_document_path() {
    let request = doc_review::ReviewRequest::new(
        doc_review::ArtifactLens::Prompt,
        doc_review::ReviewScope::Document,
        doc_review::ReviewSource::document_at("source", "C:\\private\\review.md"),
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();

    let payload = build_document_user_payload(&request, ReviewLanguage::English).unwrap();

    assert!(!payload.contains("C:\\\\private\\\\review.md"));
    assert!(!payload.contains("path_bytes"));
    assert!(!payload.contains("\"path\""));
}

#[cfg(feature = "model-transport")]
#[test]
fn oversized_decoded_response_is_content_free_and_does_not_retain_raw_text() {
    let raw_response = format!(
        "oversized-review-response-sentinel{}",
        "r".repeat(REVIEW_MAX_DECODED_RESPONSE_BYTES)
    );
    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::AnthropicMessages, raw_response);
    let settings = settings(Provider::AnthropicMessages, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::AnthropicMessages, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "oversized-response-credential".into(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(
            doc_review::ReviewRequest::document(
                doc_review::ArtifactLens::Prompt,
                "source body",
                doc_review::SourceSnapshot::default(),
            )
            .unwrap(),
            ReviewLanguage::English,
        )
        .unwrap();
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();

    let error = prepared
        .execute_with_record(
            authorization,
            &AtomicBool::new(false),
            Duration::from_secs(5),
        )
        .unwrap_err();

    assert_eq!(error.error().code(), "response_too_large");
    assert!(matches!(
        error.error(),
        ReviewError::Call {
            error: ModelCallError::ResponseTooLarge {
                byte_size,
                limit,
            },
            ..
        } if *byte_size > *limit && *limit == REVIEW_MAX_DECODED_RESPONSE_BYTES
    ));
    assert!(error.user_payload().is_none());
    assert!(error.raw_model_response().is_none());
    assert!(!format!("{error:?}").contains("oversized-review-response-sentinel"));
    assert!(requests.recv().is_ok());
}

#[cfg(feature = "model-transport")]
#[test]
fn revision_model_failure_retains_answers_but_redacts_source_answer_and_raw_response() {
    let raw_response = "raw-revision-response-sentinel";
    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::OpenAiResponses, raw_response.to_owned());
    let (request, output, answers) = revision_fixture();
    let settings = settings(Provider::OpenAiResponses, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "revision-failure-api-key".to_owned(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_revision_request(request, output, answers.clone(), ReviewLanguage::English)
        .unwrap();
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();
    let error = prepared
        .execute_with_record(
            authorization,
            &AtomicBool::new(false),
            Duration::from_secs(2),
        )
        .unwrap_err();

    assert_eq!(error.answers(), &answers);
    assert_eq!(error.raw_model_response(), Some(raw_response));
    let debug = format!("{error:?}");
    let display = format!("{error}");
    for secret in [
        "old body",
        "review-context-sentinel",
        "Change the plan title to new.",
        raw_response,
        "revision-failure-api-key",
    ] {
        assert!(!debug.contains(secret), "Debug leaked {secret}");
        assert!(!display.contains(secret), "Display leaked {secret}");
    }
    assert!(requests.recv().is_ok());
}
