//! Deterministic loopback and payload helpers shared by the Review and
//! Revision test modules. The module follows the production provider split:
//! it only builds canned wire responses and parses captured payloads.

use std::sync::Arc;
#[cfg(feature = "model-transport")]
use std::sync::mpsc::Receiver;

use super::*;
use crate::test_support::credentials::FakeCredentialStore;
#[cfg(feature = "model-transport")]
use crate::test_support::loopback::LoopbackRequest;

pub(super) fn empty_store() -> Arc<FakeCredentialStore> {
    Arc::new(FakeCredentialStore::default())
}

/// Whether any object in `value` carries `key`; schema checks walk the
/// parsed schema instead of scanning its serialized text.
#[cfg(feature = "model-transport")]
pub(super) fn contains_key(value: &serde_json::Value, key: &str) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            object.contains_key(key) || object.values().any(|value| contains_key(value, key))
        }
        serde_json::Value::Array(items) => items.iter().any(|value| contains_key(value, key)),
        _ => false,
    }
}

/// Whether any object in `value` maps `key` to exactly `expected`.
#[cfg(feature = "model-transport")]
pub(super) fn contains_key_value(
    value: &serde_json::Value,
    key: &str,
    expected: &serde_json::Value,
) -> bool {
    match value {
        serde_json::Value::Object(object) => {
            object.get(key) == Some(expected)
                || object
                    .values()
                    .any(|value| contains_key_value(value, key, expected))
        }
        serde_json::Value::Array(items) => items
            .iter()
            .any(|value| contains_key_value(value, key, expected)),
        _ => false,
    }
}

/// The frame with `path`, so a payload assertion names an entry instead of
/// scanning the serialized body.
#[cfg(feature = "model-transport")]
pub(super) fn frame_with_path<'a>(
    payload: &'a serde_json::Value,
    path: &str,
) -> &'a serde_json::Value {
    payload["frames"]
        .as_array()
        .expect("the payload carries frames")
        .iter()
        .find(|frame| frame["path"] == path)
        .unwrap_or_else(|| panic!("no frame named {path}"))
}

#[cfg(feature = "model-transport")]
pub(super) fn captured_user_payload(body: &serde_json::Value) -> serde_json::Value {
    let user_text = |messages: &[serde_json::Value]| -> String {
        let message = messages
            .iter()
            .find(|message| message["role"] == "user")
            .expect("the captured body carries a user message");
        match &message["content"] {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Array(parts) => parts
                .iter()
                .map(|part| {
                    part["text"]
                        .as_str()
                        .expect("a user text part carries its text")
                })
                .collect(),
            other => panic!("unexpected user content shape: {other}"),
        }
    };
    let text = match body.get("input").and_then(serde_json::Value::as_array) {
        Some(input) => user_text(input),
        None => user_text(
            body["messages"]
                .as_array()
                .expect("the captured body carries messages"),
        ),
    };
    serde_json::from_str(&text).expect("the captured user message is the JSON payload")
}

pub(super) fn settings(provider: Provider, base_url: &str) -> SettingsData {
    let mut settings = SettingsData::default();
    settings.model_provider = provider.key().to_owned();
    settings.model_name = "review-test-model".to_owned();
    settings.model_base_url = base_url.to_owned();
    settings
}

#[cfg(feature = "model-transport")]
pub(super) fn sse_revision_response(provider: Provider, response: &str) -> Vec<u8> {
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
pub(super) fn one_shot_server(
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
pub(super) fn provider_review_response(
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
pub(super) fn revision_fixture() -> (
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
pub(super) fn prepared_revision_for_test(
    provider: Provider,
    base_url: &str,
) -> PreparedRevisionRequest {
    let (request, output, answers) = revision_fixture();
    prepared_revision_from_parts(provider, base_url, request, output, answers)
}
pub(super) fn prepared_revision_from_parts(
    provider: Provider,
    base_url: &str,
    request: doc_review::ReviewRequest,
    output: doc_review::ReviewModelOutput,
    answers: RevisionAnswers,
) -> PreparedRevisionRequest {
    let settings = settings(provider, base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(provider, Some(base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "revision-api-key".to_owned(),
        )
        .unwrap();
    PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_revision_request(request, output, answers, ReviewLanguage::English)
        .unwrap()
}

#[cfg(feature = "model-transport")]
pub(super) fn empty_review_output(
    request: &doc_review::ReviewRequest,
) -> doc_review::ReviewModelOutput {
    doc_review::ReviewModelOutput {
        schema_version: doc_review::REVIEW_SCHEMA_VERSION.to_owned(),
        scope: request.scope,
        understood_intent: doc_review::ReviewSections {
            stated_goal: "preserve the reviewed artifact".into(),
            relevant_context: Vec::new(),
            constraints: Vec::new(),
            non_goals: Vec::new(),
            expected_deliverable: "a locally approved revision".into(),
            success_evidence: Vec::new(),
            inferred_assumptions: Vec::new(),
            unresolved_decisions: Vec::new(),
        },
        findings: Vec::new(),
        clarification_questions: Vec::new(),
    }
}
