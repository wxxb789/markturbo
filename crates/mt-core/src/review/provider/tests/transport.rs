use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::{effective_context_fixture, effective_context_skill_fixture};
use crate::credentials::CredentialVault;
use crate::model::{ConsentCapability, EndpointIdentity, ModelCallError, Provider};
use crate::review as doc_review;
use crate::review::provider::framing::document_agent_skill_request;
use crate::review::provider::test_helpers::{
    captured_user_payload, contains_key, contains_key_value, empty_review_output, empty_store,
    one_shot_server, prepared_revision_from_parts, settings,
};
use crate::review::provider::{
    PreparedReview, REVIEW_MAX_DECODED_RESPONSE_BYTES, REVIEW_MAX_OUTPUT_TOKENS,
    REVIEW_PROMPT_VERSION, ReviewDecodeError, ReviewError, ReviewLanguage, RevisionAnswers,
    inspect_document_request,
};
use crate::test_support::loopback::LoopbackRequest;

fn holding_server() -> (
    String,
    Receiver<LoopbackRequest>,
    crate::test_support::loopback::LoopGuard,
) {
    crate::test_support::loopback::serve(1, |_, _| {
        crate::test_support::loopback::CannedResponse::Hold
    })
    .into_parts()
}

#[test]
fn agent_skill_loopback_payload_comes_only_from_send_with_entries() {
    let raw_bytes = vec![0xff, 0x00, 0x80];
    let default_digest = "22".repeat(32);
    let request = doc_review::ReviewRequest::agent_skill(
        doc_review::SkillPackage::new(
            vec![
                doc_review::SkillPackageFile::text("SKILL.md", "visible entrypoint", "entrypoint")
                    .unwrap(),
                doc_review::SkillPackageFile::binary_raw(
                    "assets/raw.bin",
                    raw_bytes.clone(),
                    crate::hex::sha256(&raw_bytes),
                    "explicit selection",
                )
                .unwrap(),
                doc_review::SkillPackageFile::binary_metadata(
                    "assets/default.bin",
                    7,
                    default_digest.clone(),
                    "binary default",
                )
                .unwrap(),
            ],
            vec![
                doc_review::SkillPackageOmission::new("private/omitted.md", "not selected", false)
                    .unwrap(),
            ],
        )
        .unwrap(),
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    let expected = document_agent_skill_request(&request).unwrap();
    let expected_framed = expected.framed_payload();
    let response = serde_json::json!({
        "schema_version": doc_review::REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "agent_skill_package"},
        "understood_intent": {
            "stated_goal": "review the skill",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a structured Review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": []
    })
    .to_string();
    let (base_url, requests, _loop_guard) = one_shot_server(Provider::OpenAiChat, response);
    let settings = settings(Provider::OpenAiChat, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "loopback-secret".to_owned(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(request, ReviewLanguage::English)
        .unwrap();
    let proof = prepared.agent_skill_payload_proof().unwrap();
    assert!(proof.is_exact());
    assert_eq!(
        proof.payload_entry_count(),
        expected.payload_entries().len()
    );
    assert_eq!(proof.framed_payload_bytes(), expected_framed.len() as u64);
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();
    let result = prepared.execute(authorization).unwrap();
    assert_eq!(result.metadata.response_model(), "review-response-model");

    let (_, _, body) = requests.recv().unwrap().into_parts();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let user_payload = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(user_payload).unwrap();
    let frames = payload["frames"].as_array().unwrap();
    let expected_paths = expected
        .payload_entries()
        .iter()
        .map(|entry| entry.file().normalized_relative_path())
        .collect::<Vec<_>>();
    let actual_paths = frames
        .iter()
        .map(|frame| frame["path"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual_paths, expected_paths);
    assert!(!actual_paths.contains(&"private/omitted.md"));
    assert!(!user_payload.contains("private/omitted.md"));
    assert!(!user_payload.contains("omitted by policy"));
    for entry in expected.payload_entries() {
        let file = entry.file();
        let frame = frames
            .iter()
            .find(|frame| frame["path"] == file.normalized_relative_path())
            .unwrap();
        assert_eq!(
            frame["path_bytes"],
            serde_json::json!(file.normalized_relative_path().len())
        );
        assert_eq!(frame["content_bytes"], serde_json::json!(file.byte_size()));
        assert_eq!(frame["sha256"], serde_json::json!(file.sha256_hex()));
        assert_eq!(
            frame["inclusion_reason"],
            serde_json::json!(file.inclusion_reason())
        );
    }
    assert_eq!(
        payload["canonical_source_bytes"],
        serde_json::json!(expected_framed.len())
    );
    assert_eq!(
        payload["canonical_source_sha256"],
        serde_json::json!(crate::hex::sha256(&expected_framed))
    );
    let raw_frame = frames
        .iter()
        .find(|frame| frame["path"] == "assets/raw.bin")
        .unwrap();
    assert_eq!(raw_frame["raw_content_bytes"], serde_json::json!(raw_bytes));
    assert!(raw_frame.get("binary_metadata").is_none());
    let default_frame = frames
        .iter()
        .find(|frame| frame["path"] == "assets/default.bin")
        .unwrap();
    assert_eq!(
        default_frame["binary_metadata"],
        serde_json::json!({"byte_size": 7, "sha256": default_digest})
    );
    assert!(default_frame.get("raw_content_bytes").is_none());
}

#[test]
fn in_flight_cancellation_stops_a_waiting_loopback_request() {
    let (base_url, request_started, _loop_guard) = holding_server();
    let settings = settings(Provider::OpenAiChat, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "secret".to_owned(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(
            doc_review::ReviewRequest::document(
                doc_review::ArtifactLens::Prompt,
                "source",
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
    let cancelled = Arc::new(AtomicBool::new(false));
    let cancellation = Arc::clone(&cancelled);
    let trigger = std::thread::spawn(move || {
        request_started
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        cancellation.store(true, std::sync::atomic::Ordering::Release);
    });

    let error = prepared
        .execute_with(authorization, &cancelled, Duration::from_secs(30))
        .unwrap_err();
    trigger.join().unwrap();
    assert!(matches!(
        error,
        ReviewError::Call {
            error: ModelCallError::Cancelled,
            ..
        }
    ));
}

#[test]
fn timeout_stops_a_waiting_loopback_request() {
    let (base_url, _request_started, _loop_guard) = holding_server();
    let settings = settings(Provider::OpenAiChat, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "secret".to_owned(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(
            doc_review::ReviewRequest::document(
                doc_review::ArtifactLens::Prompt,
                "source",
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
        .execute_with(
            authorization,
            &AtomicBool::new(false),
            Duration::from_millis(100),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        ReviewError::Call {
            error: ModelCallError::Timeout,
            ..
        }
    ));
}

#[test]
fn owner_local_execution_record_retains_exact_data_but_redacts_debug_output() {
    let source = "owner-local source sentinel";
    let response = serde_json::json!({
        "schema_version": doc_review::REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "owner-local response sentinel",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a structured Review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": []
    })
    .to_string();
    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::OpenAiResponses, response.clone());
    let settings = settings(Provider::OpenAiResponses, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "owner-local-credential-sentinel".into(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(
            doc_review::ReviewRequest::document(
                doc_review::ArtifactLens::Prompt,
                source,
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

    let record = prepared
        .execute_with_record(
            authorization,
            &AtomicBool::new(false),
            Duration::from_secs(2),
        )
        .unwrap();

    assert_eq!(record.request().outbound_text(), Some(source));
    assert!(record.user_payload().contains(source));
    assert_eq!(record.raw_model_response(), response);
    assert_eq!(
        record.transport_result().metadata.response_model(),
        "review-response-model"
    );
    assert!(requests.recv().is_ok());
    let debug = format!("{record:?}");
    assert!(!debug.contains(source));
    assert!(!debug.contains("owner-local response sentinel"));
    assert!(!debug.contains("owner-local-credential-sentinel"));
}

#[test]
fn owner_local_execution_error_retains_raw_response_but_redacts_debug_output() {
    let source = "owner-local failure source sentinel";
    let raw_response = "not a Review JSON response";
    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::OpenAiResponses, raw_response.into());
    let settings = settings(Provider::OpenAiResponses, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "owner-local-failure-credential-sentinel".into(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(
            doc_review::ReviewRequest::document(
                doc_review::ArtifactLens::Prompt,
                source,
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
            Duration::from_secs(2),
        )
        .unwrap_err();

    assert_eq!(error.error().code(), "malformed_response");
    assert!(
        error
            .user_payload()
            .is_some_and(|payload| payload.contains(source))
    );
    assert_eq!(error.raw_model_response(), Some(raw_response));
    assert!(requests.recv().is_ok());
    let debug = format!("{error:?}");
    assert!(!debug.contains(source));
    assert!(!debug.contains(raw_response));
    assert!(!debug.contains("owner-local-failure-credential-sentinel"));
}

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

#[test]
fn an_absent_quote_is_reported_as_an_anchor_failure() {
    let request = doc_review::ReviewRequest::document(
        doc_review::ArtifactLens::Prompt,
        "source body",
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    let mut wire = serde_json::to_value(empty_review_output(&request)).unwrap();
    wire["findings"] = serde_json::json!([{
        "kind": "source",
        "text": "an absent quote is a finding",
        "anchor": {"kind": "document_quote", "quote": "absent from the frozen source"}
    }]);
    let (base_url, requests, _loop_guard) = one_shot_server(Provider::OpenAiChat, wire.to_string());
    let settings = settings(Provider::OpenAiChat, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "anchor-failure-secret".into(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(request, ReviewLanguage::English)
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

    assert_eq!(error.error().code(), "malformed_response");
    assert!(matches!(
        error.error(),
        ReviewError::MalformedResponse {
            reason: ReviewDecodeError::InvalidAnchor,
            ..
        }
    ));
    assert!(requests.recv().is_ok());
}

#[test]
fn valid_json_with_missing_fields_is_a_shape_failure() {
    let (base_url, requests, _loop_guard) = one_shot_server(Provider::OpenAiChat, "{}".to_string());
    let settings = settings(Provider::OpenAiChat, &base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(&base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "shape-failure-secret".into(),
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
            Duration::from_secs(2),
        )
        .unwrap_err();

    assert_eq!(error.error().code(), "malformed_response");
    assert!(matches!(
        error.error(),
        ReviewError::MalformedResponse {
            reason: ReviewDecodeError::InvalidShape,
            ..
        }
    ));
    assert!(requests.recv().is_ok());
}

#[test]
fn loopback_fixtures_cover_all_supported_wire_formats() {
    let response = serde_json::json!({
        "schema_version": doc_review::REVIEW_SCHEMA_VERSION,
        "scope": {"kind": "document"},
        "understood_intent": {
            "stated_goal": "review the source",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "a structured Review",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [],
        "clarification_questions": []
    })
    .to_string();
    for provider in Provider::ALL {
        let (base_url, requests, _loop_guard) = one_shot_server(provider, response.clone());
        let settings = settings(provider, &base_url);
        let vault = CredentialVault::with_store(empty_store());
        let endpoint = EndpointIdentity::parse(provider, Some(&base_url)).unwrap();
        vault
            .replace_session(
                endpoint.credential_target().to_string(),
                "loopback-secret".into(),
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
        let result = prepared.execute(authorization).unwrap();
        assert_eq!(result.metadata.response_model(), "review-response-model");
        assert_eq!(result.metadata.prompt_version(), REVIEW_PROMPT_VERSION);
        let (request_line, headers, body) = requests.recv().unwrap().into_parts();
        assert!(request_line.starts_with("POST /v1/"));
        assert!(headers.contains_key("authorization") || headers.contains_key("x-api-key"));
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let payload = captured_user_payload(&body);
        assert_eq!(payload["schema_version"], REVIEW_PROMPT_VERSION);
        assert_eq!(payload["operation"], "read_only_review");
        assert_eq!(payload["frames"][0]["content"], "source body");
        let serialized = body.to_string();
        assert!(!serialized.contains("loopback-secret"));
        let max_tokens = match provider {
            Provider::OpenAiResponses => &body["max_output_tokens"],
            Provider::OpenAiChat | Provider::AnthropicMessages => &body["max_tokens"],
        };
        assert_eq!(max_tokens, &serde_json::json!(REVIEW_MAX_OUTPUT_TOKENS));
        if provider == Provider::AnthropicMessages {
            for unsupported in ["minLength", "maxLength", "maxItems"] {
                assert!(
                    !contains_key(&body, unsupported),
                    "Anthropic payload retained unsupported keyword {unsupported}"
                );
            }
            assert!(contains_key_value(
                &body,
                "additionalProperties",
                &serde_json::json!(false)
            ));
            assert!(contains_key(&body, "required"));
            assert!(contains_key(&body, "enum"));
        }
    }
}

#[test]
fn effective_context_review_and_document_revision_use_existing_loopback_transport() {
    for provider in Provider::ALL {
        let request = doc_review::ReviewRequest::document(
            doc_review::ArtifactLens::Plan,
            "document-source-sentinel",
            doc_review::SourceSnapshot::new(7, 3),
        )
        .unwrap()
        .with_effective_agent_context(effective_context_fixture())
        .unwrap();
        let mut review_output = empty_review_output(&request);
        review_output.understood_intent.relevant_context =
            vec!["prior-review-evidence-sentinel".into()];
        let response = serde_json::to_string(&review_output).unwrap();
        let (base_url, requests, _loop_guard) = one_shot_server(provider, response);
        let settings = settings(provider, &base_url);
        let vault = CredentialVault::with_store(empty_store());
        let endpoint = EndpointIdentity::parse(provider, Some(&base_url)).unwrap();
        vault
            .replace_session(
                endpoint.credential_target().to_string(),
                "fixture-secret".into(),
            )
            .unwrap();
        let frozen = PreparedReview::from_settings(&settings, &vault)
            .unwrap()
            .bind_document_request(request.clone(), ReviewLanguage::English)
            .unwrap();
        let mut consent = ConsentCapability::from_decision(
            frozen.disclosure(),
            crate::model::ConsentDecision::Approve,
        );
        let authorization = frozen.authorize(&mut consent).unwrap();
        let record = frozen
            .execute_with_record(
                authorization,
                &AtomicBool::new(false),
                Duration::from_secs(5),
            )
            .unwrap();
        let (_, _, body) = requests
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .into_parts();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let sent = body.to_string();
        assert!(sent.contains("selected-context-sentinel"));
        assert!(!sent.contains("unselected-context-sentinel"));
        assert!(!sent.contains("discovery_digest"));
        let payload: serde_json::Value = serde_json::from_str(record.user_payload()).unwrap();
        assert_eq!(
            payload["effective_agent_context"]["contents"][0]["text"],
            "selected-context-sentinel"
        );
        assert_eq!(record.request(), &request);

        let revision_response = serde_json::json!({
            "schema_version": "revision-v1", "groups": [], "question_coverage": [],
        })
        .to_string();
        let (base_url, requests, _loop_guard) = one_shot_server(provider, revision_response);
        let frozen = prepared_revision_from_parts(
            provider,
            &base_url,
            request,
            review_output,
            RevisionAnswers::empty(),
        );
        assert_eq!(
            frozen.disclosure().scope().kind(),
            crate::model::OutboundScopeKind::Document
        );
        let mut consent = ConsentCapability::from_decision(
            frozen.disclosure(),
            crate::model::ConsentDecision::Approve,
        );
        let authorization = frozen.authorize(&mut consent).unwrap();
        let record = frozen
            .execute_with_record(
                authorization,
                &AtomicBool::new(false),
                Duration::from_secs(5),
            )
            .unwrap();
        let payload: serde_json::Value = serde_json::from_str(record.user_payload()).unwrap();
        assert_eq!(payload["scope"], "document");
        assert_eq!(payload["source"], "document-source-sentinel");
        assert_eq!(payload["effective_agent_context_resent"], false);
        assert!(payload.get("effective_agent_context").is_none());
        assert_eq!(
            payload["review_context"]["understood_intent"]["relevant_context"][0],
            "prior-review-evidence-sentinel"
        );
        let (_, _, body) = requests
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .into_parts();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let sent = body.to_string();
        assert!(!sent.contains("selected-context-sentinel"));
        assert!(!sent.contains("unselected-context-sentinel"));
        assert!(!sent.contains("discovery_digest"));
        assert!(record.transport_result().proposal().hunks().is_empty());
    }
}

#[test]
fn skill_context_review_and_source_only_revision_use_existing_loopback_transport() {
    for provider in Provider::ALL {
        let request = effective_context_skill_fixture();
        let expected = document_agent_skill_request(&request).unwrap();
        let output = empty_review_output(&request);
        let (base_url, requests, _loop_guard) =
            one_shot_server(provider, serde_json::to_string(&output).unwrap());
        let settings = settings(provider, &base_url);
        let vault = CredentialVault::with_store(empty_store());
        let endpoint = EndpointIdentity::parse(provider, Some(&base_url)).unwrap();
        vault
            .replace_session(
                endpoint.credential_target().to_string(),
                "fixture-secret".into(),
            )
            .unwrap();
        let review = PreparedReview::from_settings(&settings, &vault)
            .unwrap()
            .bind_document_request(request.clone(), ReviewLanguage::English)
            .unwrap();
        assert_eq!(
            review.disclosure().scope().kind(),
            crate::model::OutboundScopeKind::AgentSkillPackage
        );
        assert_eq!(
            review
                .disclosure()
                .scope()
                .agent_skill_inventory()
                .unwrap()
                .files()
                .len(),
            4
        );
        assert_eq!(
            review
                .disclosure()
                .scope()
                .effective_context_sources()
                .len(),
            1
        );
        let mut consent = ConsentCapability::from_decision(
            review.disclosure(),
            crate::model::ConsentDecision::Approve,
        );
        let authorization = review.authorize(&mut consent).unwrap();
        let record = review
            .execute_with_record(
                authorization,
                &AtomicBool::new(false),
                Duration::from_secs(5),
            )
            .unwrap();
        let (_, _, body) = requests
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .into_parts();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let sent = body.to_string();
        assert!(sent.contains("selected-context-sentinel"));
        assert!(!sent.contains("unselected-context-sentinel"));
        assert!(!sent.contains("discovery_digest"));
        let payload: serde_json::Value = serde_json::from_str(record.user_payload()).unwrap();
        assert_eq!(payload["scope"], "agent_skill_package");
        assert_eq!(payload["frames"].as_array().unwrap().len(), 4);
        for (entry, frame) in expected
            .payload_entries()
            .iter()
            .zip(payload["frames"].as_array().unwrap())
        {
            assert_eq!(frame["path"], entry.file().normalized_relative_path());
            assert_eq!(frame["content_bytes"], entry.file().byte_size());
            assert_eq!(frame["inclusion_reason"], entry.file().inclusion_reason());
            assert_eq!(frame["sha256"], entry.file().sha256_hex());
        }
        assert_eq!(
            payload["canonical_source_sha256"],
            inspect_document_request(&request)
                .unwrap()
                .canonical_sha256()
        );

        let raw = serde_json::json!({
            "schema_version": "revision-v1", "groups": [{
                "rationale": "clarify the entrypoint", "edits": [{
                    "range": {"start": 0, "end": "entrypoint old".len()},
                    "expected_source": "entrypoint old", "replacement": "entrypoint new"
                }]
            }], "question_coverage": []
        })
        .to_string();
        let (base_url, requests, _loop_guard) = one_shot_server(provider, raw);
        let revision = prepared_revision_from_parts(
            provider,
            &base_url,
            request,
            output,
            RevisionAnswers::empty(),
        );
        assert_eq!(
            revision
                .disclosure()
                .scope()
                .agent_skill_inventory()
                .unwrap()
                .files()
                .len(),
            4
        );
        assert!(
            revision
                .disclosure()
                .scope()
                .effective_context_sources()
                .is_empty()
        );
        let mut consent = ConsentCapability::from_decision(
            revision.disclosure(),
            crate::model::ConsentDecision::Approve,
        );
        let authorization = revision.authorize(&mut consent).unwrap();
        let record = revision
            .execute_with_record(
                authorization,
                &AtomicBool::new(false),
                Duration::from_secs(5),
            )
            .unwrap();
        let (_, _, body) = requests
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .into_parts();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let sent = body.to_string();
        assert!(!sent.contains("selected-context-sentinel"));
        assert!(!sent.contains("unselected-context-sentinel"));
        assert!(!sent.contains("discovery_digest"));
        let payload: serde_json::Value = serde_json::from_str(record.user_payload()).unwrap();
        assert_eq!(payload["scope"], "agent_skill_package");
        assert_eq!(payload["frames"].as_array().unwrap().len(), 4);
        assert_eq!(payload["active_entrypoint"]["path"], "SKILL.md");
        assert_eq!(payload["effective_agent_context_resent"], false);
        assert!(payload.get("effective_agent_context").is_none());
        assert_eq!(
            record.transport_result().proposal().accept_all(),
            "entrypoint new"
        );
    }
}
