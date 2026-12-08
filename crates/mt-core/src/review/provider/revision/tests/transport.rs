use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::super::super::REVIEW_MAX_OUTPUT_TOKENS;
use super::super::super::test_helpers::{
    captured_user_payload, contains_key, contains_key_value, empty_review_output, empty_store,
    frame_with_path, one_shot_server, prepared_revision_for_test, prepared_revision_from_parts,
    revision_fixture, settings,
};
use super::super::*;
use super::valid_revision_response;
use crate::credentials::CredentialVault;
use crate::model::{ConsentCapability, EndpointIdentity, ModelCallError, Provider};
use crate::review::ByteRange;
use crate::review::revision::ChangeId;

#[test]
fn revision_loopback_fixtures_cover_all_supported_provider_wire_formats() {
    for provider in Provider::ALL {
        let (base_url, requests, _loop_guard) =
            one_shot_server(provider, valid_revision_response());
        let prepared = prepared_revision_for_test(provider, &base_url);
        let disclosure = prepared.disclosure().clone();
        let mut consent =
            ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
        let authorization = prepared.authorize(&mut consent).unwrap();
        let result = prepared.execute(authorization).unwrap();
        assert_eq!(result.prompt_version(), "revision-v1");
        assert_eq!(
            result.proposal().source(),
            revision_fixture().0.outbound_text().unwrap()
        );
        assert_eq!(result.proposal().hunks()[0].change_id(), ChangeId(0));
        assert_eq!(result.proposal().hunks()[0].replacement(), "title: new");
        assert_eq!(result.question_coverage().len(), 3);
        assert!(matches!(
            result.question_coverage()[0].status(),
            RevisionQuestionCoverageStatus::Represented { change_ids }
                if change_ids == &vec![ChangeId(0)]
        ));
        assert!(matches!(
            result.question_coverage()[1].status(),
            RevisionQuestionCoverageStatus::IntentionallyOmitted { reason }
                if !reason.is_empty()
        ));
        assert!(matches!(
            result.question_coverage()[2].status(),
            RevisionQuestionCoverageStatus::NotAddressed
        ));
        assert_eq!(
            result.proposal().reject_all(),
            revision_fixture().0.outbound_text().unwrap()
        );

        let (request_line, headers, body) = requests.recv().unwrap().into_parts();
        assert!(request_line.starts_with("POST /v1/"));
        assert!(headers.contains_key("authorization") || headers.contains_key("x-api-key"));
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let payload = captured_user_payload(&body);
        assert_eq!(payload["schema_version"], "revision-v1");
        assert_eq!(
            payload["source"],
            revision_fixture().0.outbound_text().unwrap()
        );
        assert_eq!(
            payload["review_context"]["understood_intent"]["relevant_context"][0],
            "review-context-sentinel"
        );
        assert_eq!(payload["answers"][0]["state"], "answered");
        assert_eq!(
            payload["answers"][0]["answer"],
            "Change the plan title to new."
        );
        assert_eq!(payload["answers"][1]["state"], "intentionally_unspecified");
        assert!(payload["answers"][1].get("answer").is_none());
        assert_eq!(payload["answers"][2]["state"], "unanswered");
        assert!(payload["answers"][2].get("answer").is_none());
        let serialized = body.to_string();
        assert!(!serialized.contains("workspace-only-sentinel"));
        assert!(!serialized.contains("revision-api-key"));
        let max_tokens = match provider {
            Provider::OpenAiResponses => &body["max_output_tokens"],
            Provider::OpenAiChat | Provider::AnthropicMessages => &body["max_tokens"],
        };
        assert_eq!(max_tokens, &serde_json::json!(REVIEW_MAX_OUTPUT_TOKENS));
        match provider {
            Provider::OpenAiResponses => {
                assert_eq!(body["reasoning"]["effort"], serde_json::json!("medium"));
            }
            Provider::OpenAiChat => {
                assert_eq!(body["reasoning_effort"], serde_json::json!("medium"));
            }
            Provider::AnthropicMessages => {
                assert_eq!(body["thinking"]["type"], serde_json::json!("enabled"));
                assert_eq!(body["thinking"]["budget_tokens"], serde_json::json!(8_000));
                assert!(contains_key_value(
                    &body,
                    "additionalProperties",
                    &serde_json::json!(false)
                ));
                assert!(contains_key(&body, "question_coverage"));
                assert!(!contains_key(&body, "line_range"));
            }
        }
    }
}

#[test]
fn revision_streaming_reassembles_exact_json_chunks() {
    let expected_response = valid_revision_response();
    for provider in Provider::ALL {
        let (base_url, requests, _loop_guard) =
            one_shot_server(provider, expected_response.clone());
        let prepared = prepared_revision_for_test(provider, &base_url);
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

        assert_eq!(record.raw_model_response(), expected_response.as_str());
        let (_, _, body) = requests.recv().unwrap().into_parts();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["stream"], serde_json::json!(true));
    }
}

#[test]
fn revision_response_limit_stops_stream_and_retains_only_answers() {
    let oversized_response = "x".repeat(REVISION_MAX_DECODED_RESPONSE_BYTES + 1);
    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::OpenAiResponses, oversized_response);
    let (request, output, answers) = revision_fixture();
    let prepared = prepared_revision_from_parts(
        Provider::OpenAiResponses,
        &base_url,
        request,
        output,
        answers.clone(),
    );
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

    assert_eq!(
        error.error(),
        RevisionError::Call(ModelCallError::ResponseTooLarge {
            byte_size: REVISION_MAX_DECODED_RESPONSE_BYTES + 1,
            limit: REVISION_MAX_DECODED_RESPONSE_BYTES,
        })
    );
    assert_eq!(error.answers(), &answers);
    assert!(error.user_payload().is_none());
    assert!(error.raw_model_response().is_none());
    assert!(requests.recv().is_ok());
}

#[test]
fn revision_request_failure_carries_the_status_hints() {
    for (status, expected) in [
        ("401 Unauthorized", "authentication"),
        ("429 Too Many Requests", "rate-limited"),
    ] {
        let (base_url, requests, _loop_guard) = crate::test_support::loopback::serve_once(
            crate::test_support::loopback::CannedResponse::status(status, Vec::new(), "{}"),
        )
        .into_parts();
        let prepared = prepared_revision_for_test(Provider::OpenAiChat, &base_url);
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

        let RevisionError::Call(ModelCallError::RequestFailed { hint }) = error.error() else {
            panic!("{status}: expected RequestFailed, got {:?}", error.error());
        };
        assert!(hint.contains(expected), "{status}: {hint}");
        assert!(format!("{error}").contains(hint), "{status}: {error}");
        assert!(requests.recv_timeout(Duration::from_secs(10)).is_ok());
    }
}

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

#[test]
fn revision_selection_provider_ranges_are_relative_but_local_hunks_are_absolute() {
    let source = "prefix\nold\nsuffix";
    let start = source.find("old").unwrap() as u64;
    let end = start + 3;
    let request = doc_review::ReviewRequest::selection(
        doc_review::ArtifactLens::Prompt,
        source,
        ByteRange::new(start, end).unwrap(),
        doc_review::SourceSnapshot::new(12, 4),
    )
    .unwrap();
    let output = empty_review_output(&request);
    let answers = RevisionAnswers::empty();
    let response = serde_json::json!({
        "schema_version": "revision-v1",
        "groups": [{
            "rationale": "Replace the selected placeholder.",
            "edits": [{
                "range": {"start": 0, "end": 3},
                "expected_source": "old",
                "replacement": "new"
            }]
        }],
        "question_coverage": []
    })
    .to_string();
    let (base_url, requests, _loop_guard) = one_shot_server(Provider::OpenAiChat, response);
    let prepared =
        prepared_revision_from_parts(Provider::OpenAiChat, &base_url, request, output, answers);
    let expected_payload = prepared.payload().to_owned();
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();
    let result = prepared.execute(authorization).unwrap();
    assert_eq!(result.proposal().source(), source);
    assert_eq!(
        result.proposal().hunks()[0].source(),
        ByteRange::new(start, end).unwrap()
    );
    assert_eq!(result.proposal().accept_all(), "prefix\nnew\nsuffix");

    let (_, _, body) = requests.recv().unwrap().into_parts();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let user_payload = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "user")
        .and_then(|message| message["content"].as_str())
        .unwrap();
    assert_eq!(user_payload, expected_payload);
    let payload: serde_json::Value = serde_json::from_str(user_payload).unwrap();
    assert_eq!(
        payload["coordinate_space"],
        serde_json::json!("selection_relative")
    );
    assert_eq!(payload["source"], serde_json::json!("old"));
    assert_eq!(
        payload["source_sha256"],
        serde_json::json!(crate::hex::sha256(b"old"))
    );
    assert_ne!(
        payload["source_sha256"],
        serde_json::json!(crate::hex::sha256(source.as_bytes()))
    );
    assert!(payload["package_sha256"].is_null());
    let payload_text = payload.to_string();
    assert!(!payload_text.contains("prefix"));
    assert!(!payload_text.contains("suffix"));
}

#[test]
fn revision_agent_skill_uses_dedicated_payload_and_only_active_entrypoint_can_change() {
    let package = doc_review::SkillPackage::new(
        vec![
            doc_review::SkillPackageFile::text("SKILL.md", "entrypoint old", "entrypoint").unwrap(),
            doc_review::SkillPackageFile::text(
                "references/supporting.md",
                "supporting workspace sentinel",
                "supporting context",
            )
            .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let request =
        doc_review::ReviewRequest::agent_skill(package, doc_review::SourceSnapshot::new(18, 2))
            .unwrap();
    let output = empty_review_output(&request);
    let response = serde_json::json!({
        "schema_version": "revision-v1",
        "groups": [{
            "rationale": "Clarify the active skill entrypoint.",
            "edits": [{
                "range": {"start": 0, "end": "entrypoint old".len()},
                "expected_source": "entrypoint old",
                "replacement": "entrypoint new"
            }]
        }],
        "question_coverage": []
    })
    .to_string();
    let (base_url, requests, _loop_guard) = one_shot_server(Provider::OpenAiResponses, response);
    let prepared = prepared_revision_from_parts(
        Provider::OpenAiResponses,
        &base_url,
        request,
        output,
        RevisionAnswers::empty(),
    );
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();
    let result = prepared.execute(authorization).unwrap();
    assert_eq!(result.proposal().source(), "entrypoint old");
    assert_eq!(result.proposal().accept_all(), "entrypoint new");

    let (_, _, body) = requests.recv().unwrap().into_parts();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let payload = captured_user_payload(&body);
    assert_eq!(payload["schema_version"], "revision-v1");
    assert_eq!(payload["operation"], "revision");
    assert_eq!(payload["active_entrypoint"]["path"], "SKILL.md");
    assert_eq!(payload["active_entrypoint"]["content"], "entrypoint old");
    let frame = frame_with_path(&payload, "references/supporting.md");
    assert_eq!(frame["content"], "supporting workspace sentinel");
    assert!(!body.to_string().contains("read_only_review"));
}

#[test]
fn revision_agent_skill_supporting_bytes_invalidate_previous_authorization() {
    let first_package = doc_review::SkillPackage::new(
        vec![
            doc_review::SkillPackageFile::text("SKILL.md", "entrypoint", "entrypoint").unwrap(),
            doc_review::SkillPackageFile::text(
                "references/supporting.md",
                "supporting-v1",
                "supporting context",
            )
            .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let second_package = doc_review::SkillPackage::new(
        vec![
            doc_review::SkillPackageFile::text("SKILL.md", "entrypoint", "entrypoint").unwrap(),
            doc_review::SkillPackageFile::text(
                "references/supporting.md",
                "supporting-v2",
                "supporting context",
            )
            .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let first_request = doc_review::ReviewRequest::agent_skill(
        first_package,
        doc_review::SourceSnapshot::new(18, 2),
    )
    .unwrap();
    let second_request = doc_review::ReviewRequest::agent_skill(
        second_package,
        doc_review::SourceSnapshot::new(18, 2),
    )
    .unwrap();
    let first_output = empty_review_output(&first_request);
    let second_output = empty_review_output(&second_request);
    let first = prepared_revision_from_parts(
        Provider::OpenAiResponses,
        "http://127.0.0.1:1/v1/",
        first_request,
        first_output,
        RevisionAnswers::empty(),
    );
    let second = prepared_revision_from_parts(
        Provider::OpenAiResponses,
        "http://127.0.0.1:1/v1/",
        second_request,
        second_output,
        RevisionAnswers::empty(),
    );

    let expected_binding =
        revision_request_binding(first.request(), first.review_output(), first.answers()).unwrap();
    assert_eq!(
        first.disclosure().revision_binding(),
        Some(&expected_binding)
    );

    assert_ne!(
        first.disclosure().revision_binding(),
        second.disclosure().revision_binding()
    );
    assert_ne!(
        first
            .disclosure()
            .revision_binding()
            .unwrap()
            .source_sha256(),
        second
            .disclosure()
            .revision_binding()
            .unwrap()
            .source_sha256()
    );
    let disclosure = first.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = first.authorize(&mut consent).unwrap();
    let error = second
        .execute_with_record(
            authorization,
            &AtomicBool::new(false),
            Duration::from_secs(2),
        )
        .unwrap_err();
    assert_eq!(error.error(), RevisionError::AuthorizationMismatch);
}

#[test]
fn revision_empty_groups_are_a_valid_no_safe_change_when_coverage_is_complete() {
    let mut wire: serde_json::Value = serde_json::from_str(&valid_revision_response()).unwrap();
    wire["groups"] = serde_json::json!([]);
    wire["question_coverage"][0]["status"] = serde_json::json!({
        "kind": "intentionally_omitted",
        "reason": "The answered question is intentionally not written."
    });
    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::OpenAiResponses, wire.to_string());
    let prepared = prepared_revision_for_test(Provider::OpenAiResponses, &base_url);
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();
    let result = prepared.execute(authorization).unwrap();
    assert!(result.proposal().hunks().is_empty());
    assert_eq!(
        result.proposal().reject_all(),
        revision_fixture().0.outbound_text().unwrap()
    );
    assert!(matches!(
        result.question_coverage()[0].status(),
        RevisionQuestionCoverageStatus::IntentionallyOmitted { reason }
            if !reason.is_empty()
    ));
    assert!(matches!(
        result.question_coverage()[1].status(),
        RevisionQuestionCoverageStatus::IntentionallyOmitted { reason }
            if !reason.is_empty()
    ));
    assert!(matches!(
        result.question_coverage()[2].status(),
        RevisionQuestionCoverageStatus::NotAddressed
    ));
    assert!(requests.recv().is_ok());
}
