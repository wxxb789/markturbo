#[cfg(feature = "model-transport")]
use super::super::super::schema::domain_review_schema;
#[cfg(feature = "model-transport")]
use super::super::super::test_helpers::{
    empty_review_output, one_shot_server, prepared_revision_from_parts,
};
use super::super::super::test_helpers::{
    empty_store, prepared_revision_for_test, revision_fixture, settings,
};
use super::super::*;
#[cfg(feature = "model-transport")]
use super::valid_revision_response;
use crate::credentials::CredentialVault;
#[cfg(feature = "model-transport")]
use crate::model::transport::ExchangeError;
use crate::model::{
    ConsentCapability, EndpointIdentity, ModelCallError, ModelOperation, ModelRequestDisclosure,
    Provider, RevisionRequestBinding,
};
use crate::review::revision::ChangeId;

#[test]
fn revision_uses_fresh_revision_consent_and_not_review_consent() {
    let base_url = "http://127.0.0.1:1/v1/";
    let (request, _, _) = revision_fixture();
    let settings = settings(Provider::OpenAiResponses, base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "revision-consent-secret".to_owned(),
        )
        .unwrap();

    let review = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(request, ReviewLanguage::English)
        .unwrap();
    let review_disclosure = review.disclosure().clone();
    let mut review_consent = ConsentCapability::from_decision(
        &review_disclosure,
        crate::model::ConsentDecision::Approve,
    );

    let revision = prepared_revision_for_test(Provider::OpenAiResponses, base_url);
    assert_eq!(revision.disclosure().operation(), ModelOperation::Revision);
    assert!(revision.disclosure().is_revision_scope_allowed());
    let binding = revision.disclosure().revision_binding().unwrap();
    assert_eq!(binding.source_revision(), 7);
    assert_eq!(binding.source_generation(), 3);
    assert_ne!(binding.source_sha256(), &[0; 32]);
    assert_ne!(binding.artifact_lens_digest(), &[0; 32]);
    assert_ne!(binding.review_context_digest(), &[0; 32]);
    assert_ne!(binding.answers_digest(), &[0; 32]);
    assert!(revision.authorize(&mut review_consent).is_err());

    let disclosure = revision.disclosure().clone();
    let mut revision_consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    assert!(revision.authorize(&mut revision_consent).is_ok());
    assert!(revision.authorize(&mut revision_consent).is_err());
}

#[test]
fn revision_disclosure_sizes_match_the_exact_review_and_answer_payloads() {
    let prepared = prepared_revision_for_test(Provider::OpenAiResponses, "http://127.0.0.1:1/v1/");
    let answer_records = prepared
        .answers()
        .validate_against(prepared.review_output())
        .unwrap();
    let details = prepared
        .disclosure()
        .revision_details()
        .expect("Revision consent must disclose its additional outbound payloads");
    let expected_binding = revision_request_binding(
        prepared.request(),
        prepared.review_output(),
        prepared.answers(),
    )
    .unwrap();
    assert_eq!(
        prepared.disclosure().revision_binding(),
        Some(&expected_binding)
    );

    assert_eq!(
        details.review_context_bytes(),
        serde_json::to_vec(prepared.review_output()).unwrap().len() as u64
    );
    assert_eq!(
        details.answers_bytes(),
        serde_json::to_vec(&answer_records).unwrap().len() as u64
    );
    assert_eq!(details.answer_count(), answer_records.len() as u32);

    let payload: serde_json::Value = serde_json::from_str(prepared.payload()).unwrap();
    assert_eq!(
        payload["review_context"],
        serde_json::to_value(prepared.review_output()).unwrap()
    );
    assert_eq!(
        payload["answers"],
        serde_json::to_value(answer_records).unwrap()
    );
}

#[test]
fn revision_authorize_preserves_each_consent_failure_semantic() {
    let base_url = "http://127.0.0.1:1/v1/";
    let revision = prepared_revision_for_test(Provider::OpenAiResponses, base_url);
    let disclosure = revision.disclosure().clone();

    let mut cancelled =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Cancel);
    assert!(matches!(
        revision.authorize(&mut cancelled),
        Err(RevisionError::ConsentCancelled)
    ));

    let unbound = ModelRequestDisclosure::new(
        ModelOperation::Revision,
        disclosure.endpoint().clone(),
        disclosure.scope().clone(),
    );
    let mut rejected =
        ConsentCapability::from_decision(&unbound, crate::model::ConsentDecision::Approve);
    assert!(matches!(
        revision.authorize(&mut rejected),
        Err(RevisionError::ConsentRejected)
    ));

    let mut consumed =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    assert!(revision.authorize(&mut consumed).is_ok());
    assert!(matches!(
        revision.authorize(&mut consumed),
        Err(RevisionError::ConsentConsumed)
    ));

    let mismatched = ModelRequestDisclosure::revision_with_details(
        disclosure.endpoint().clone(),
        disclosure.scope().clone(),
        RevisionRequestBinding::new([9; 32], 7, 3, [4; 32], [5; 32], [6; 32]),
        disclosure
            .revision_details()
            .expect("prepared Revision disclosure must include details"),
    );
    let mut mismatch =
        ConsentCapability::from_decision(&mismatched, crate::model::ConsentDecision::Approve);
    assert!(matches!(
        revision.authorize(&mut mismatch),
        Err(RevisionError::ConsentMismatch)
    ));
}

#[test]
fn revision_binding_requires_complete_three_state_answers() {
    let base_url = "http://127.0.0.1:1/v1/";
    let (request, output, _) = revision_fixture();
    let partial_answers =
        RevisionAnswers::new(vec![RevisionAnswer::answered("only one answer")]).unwrap();
    let settings = settings(Provider::OpenAiResponses, base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "revision-answers-secret".to_owned(),
        )
        .unwrap();

    let result = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_revision_request(request, output, partial_answers, ReviewLanguage::English);
    assert!(result.is_err(), "a revision cannot omit a question state");
}

#[test]
fn recovery_binding_preserves_provider_invalid_answer_drafts() {
    let (request, output, _) = revision_fixture();
    let incomplete =
        RevisionAnswers::for_recovery(vec![RevisionAnswer::answered("draft")]).unwrap();
    assert!(matches!(
        incomplete.validate_against(&output),
        Err(RevisionAnswerError::QuestionCountMismatch { .. })
    ));
    let incomplete_binding = revision_request_binding(&request, &output, &incomplete)
        .expect("recovery binding must preserve incomplete answer drafts");

    let empty_answer =
        RevisionAnswers::for_recovery(vec![RevisionAnswer::answered(String::new())]).unwrap();
    assert!(matches!(
        empty_answer.validate_against(&output),
        Err(RevisionAnswerError::EmptyAnswer)
    ));
    let empty_binding = revision_request_binding(&request, &output, &empty_answer)
        .expect("recovery binding must preserve unvalidated answer text");
    assert_ne!(
        incomplete_binding.answers_digest(),
        empty_binding.answers_digest()
    );
}

#[test]
fn revision_authorization_cannot_cross_source_or_review_context_bindings() {
    let base_url = "http://127.0.0.1:1/v1/";
    let first = prepared_revision_for_test(Provider::OpenAiResponses, base_url);
    let first_disclosure = first.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&first_disclosure, crate::model::ConsentDecision::Approve);
    let authorization = first.authorize(&mut consent).unwrap();

    let (mut request, output, answers) = revision_fixture();
    request.snapshot = doc_review::SourceSnapshot::new(8, 3);
    let settings = settings(Provider::OpenAiResponses, base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "revision-binding-secret".to_owned(),
        )
        .unwrap();
    let changed = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_revision_request(request, output, answers, ReviewLanguage::English)
        .unwrap();
    assert!(changed.execute(authorization).is_err());

    let changed_digest = ModelRequestDisclosure::revision_with_details(
        first_disclosure.endpoint().clone(),
        first_disclosure.scope().clone(),
        RevisionRequestBinding::new([9; 32], 7, 3, [4; 32], [5; 32], [6; 32]),
        first_disclosure
            .revision_details()
            .expect("prepared Revision disclosure must include details"),
    );
    let mut second_consent =
        ConsentCapability::from_decision(&first_disclosure, crate::model::ConsentDecision::Approve);
    assert!(second_consent.authorize(&changed_digest).is_err());
}

#[cfg(feature = "model-transport")]
#[test]
fn revision_wire_groups_require_strict_fields_and_complete_question_coverage() {
    let valid = valid_revision_response();
    let mut variants = Vec::new();

    let mut top_level_unknown: serde_json::Value = serde_json::from_str(&valid).unwrap();
    top_level_unknown["unexpected"] = serde_json::json!(true);
    variants.push(("top-level unknown", top_level_unknown));

    let mut group_unknown: serde_json::Value = serde_json::from_str(&valid).unwrap();
    group_unknown["groups"][0]["unexpected"] = serde_json::json!(true);
    variants.push(("group unknown", group_unknown));

    let mut edit_unknown: serde_json::Value = serde_json::from_str(&valid).unwrap();
    edit_unknown["groups"][0]["edits"][0]["line_range"] = serde_json::json!({"start": 1, "end": 1});
    variants.push(("edit line range", edit_unknown));

    let mut missing_expected: serde_json::Value = serde_json::from_str(&valid).unwrap();
    missing_expected["groups"][0]["edits"][0]
        .as_object_mut()
        .unwrap()
        .remove("expected_source");
    variants.push(("missing expected source", missing_expected));

    let mut missing_rationale: serde_json::Value = serde_json::from_str(&valid).unwrap();
    missing_rationale["groups"][0]
        .as_object_mut()
        .unwrap()
        .remove("rationale");
    variants.push(("missing rationale", missing_rationale));

    let mut missing_question_id: serde_json::Value = serde_json::from_str(&valid).unwrap();
    missing_question_id["question_coverage"][0]
        .as_object_mut()
        .unwrap()
        .remove("question_id");
    variants.push(("missing question id", missing_question_id));

    let mut missing_status: serde_json::Value = serde_json::from_str(&valid).unwrap();
    missing_status["question_coverage"][0]
        .as_object_mut()
        .unwrap()
        .remove("status");
    variants.push(("missing coverage status", missing_status));

    let mut unknown_status_kind: serde_json::Value = serde_json::from_str(&valid).unwrap();
    unknown_status_kind["question_coverage"][0]["status"]["kind"] = serde_json::json!("unknown");
    variants.push(("unknown coverage status", unknown_status_kind));

    let mut represented_without_changes: serde_json::Value = serde_json::from_str(&valid).unwrap();
    represented_without_changes["question_coverage"][0]["status"]["change_ids"] =
        serde_json::json!([]);
    variants.push(("represented without changes", represented_without_changes));

    let mut represented_unknown_change: serde_json::Value = serde_json::from_str(&valid).unwrap();
    represented_unknown_change["question_coverage"][0]["status"]["change_ids"] =
        serde_json::json!([99]);
    variants.push(("represented unknown change", represented_unknown_change));

    let mut represented_duplicate_change: serde_json::Value = serde_json::from_str(&valid).unwrap();
    represented_duplicate_change["question_coverage"][0]["status"]["change_ids"] =
        serde_json::json!([0, 0]);
    variants.push(("represented duplicate change", represented_duplicate_change));

    let mut represented_sequence_status: serde_json::Value = serde_json::from_str(&valid).unwrap();
    represented_sequence_status["question_coverage"][0]["status"] =
        serde_json::json!(["represented", [0]]);
    let (sequence_request, sequence_output, sequence_answers) = revision_fixture();
    assert_eq!(
        decode_revision_capture(
            &sequence_request,
            &sequence_output,
            &sequence_answers,
            &represented_sequence_status.to_string(),
        )
        .unwrap_err(),
        RevisionError::MalformedResponse
    );
    variants.push(("represented sequence status", represented_sequence_status));

    let mut omitted_without_reason: serde_json::Value = serde_json::from_str(&valid).unwrap();
    omitted_without_reason["question_coverage"][1]["status"] = serde_json::json!({
        "kind": "intentionally_omitted"
    });
    variants.push(("omitted without reason", omitted_without_reason));

    let mut omitted_blank_reason: serde_json::Value = serde_json::from_str(&valid).unwrap();
    omitted_blank_reason["question_coverage"][1]["status"]["reason"] = serde_json::json!(" ");
    variants.push(("omitted blank reason", omitted_blank_reason));

    let mut not_addressed_extra: serde_json::Value = serde_json::from_str(&valid).unwrap();
    not_addressed_extra["question_coverage"][2]["status"]["reason"] =
        serde_json::json!("unexpected");
    variants.push(("not addressed extra field", not_addressed_extra));

    let mut represented_extra: serde_json::Value = serde_json::from_str(&valid).unwrap();
    represented_extra["question_coverage"][0]["status"]["reason"] = serde_json::json!("unexpected");
    variants.push(("represented extra field", represented_extra));

    let mut omitted_extra: serde_json::Value = serde_json::from_str(&valid).unwrap();
    omitted_extra["question_coverage"][1]["status"]["extra"] = serde_json::json!(true);
    variants.push(("omitted extra field", omitted_extra));

    let mut out_of_range_question: serde_json::Value = serde_json::from_str(&valid).unwrap();
    out_of_range_question["question_coverage"][0]["question_index"] = serde_json::json!(99);
    variants.push(("out of range question index", out_of_range_question));

    let mut duplicate_question: serde_json::Value = serde_json::from_str(&valid).unwrap();
    duplicate_question["question_coverage"][1]["question_index"] = serde_json::json!(0);
    variants.push(("duplicate question index", duplicate_question));

    let mut answered_not_addressed: serde_json::Value = serde_json::from_str(&valid).unwrap();
    answered_not_addressed["question_coverage"][0]["status"] =
        serde_json::json!({"kind": "not_addressed"});
    variants.push(("answered not addressed", answered_not_addressed));

    let mut unanswered_represented: serde_json::Value = serde_json::from_str(&valid).unwrap();
    unanswered_represented["question_coverage"][2]["status"] =
        serde_json::json!({"kind": "represented", "change_ids": [0]});
    variants.push(("unanswered represented", unanswered_represented));

    let mut unspecified_represented: serde_json::Value = serde_json::from_str(&valid).unwrap();
    unspecified_represented["question_coverage"][1]["status"] =
        serde_json::json!({"kind": "represented", "change_ids": [0]});
    variants.push(("unspecified represented", unspecified_represented));

    let mut missing_replacement: serde_json::Value = serde_json::from_str(&valid).unwrap();
    missing_replacement["groups"][0]["edits"][0]
        .as_object_mut()
        .unwrap()
        .remove("replacement");
    variants.push(("missing replacement", missing_replacement));

    let mut out_of_range: serde_json::Value = serde_json::from_str(&valid).unwrap();
    out_of_range["groups"][0]["edits"][0]["range"]["end"] = serde_json::json!(u64::MAX);
    variants.push(("out of range", out_of_range));

    let mut incomplete_coverage: serde_json::Value = serde_json::from_str(&valid).unwrap();
    incomplete_coverage["question_coverage"]
        .as_array_mut()
        .unwrap()
        .pop();
    variants.push(("incomplete question coverage", incomplete_coverage));

    let mut wrong_question_id: serde_json::Value = serde_json::from_str(&valid).unwrap();
    wrong_question_id["question_coverage"][0]["question_id"] =
        serde_json::json!("wrong-question-id");
    variants.push(("wrong question id", wrong_question_id));

    for (label, wire) in variants {
        let (base_url, requests, _loop_guard) =
            one_shot_server(Provider::OpenAiResponses, wire.to_string());
        let prepared = prepared_revision_for_test(Provider::OpenAiResponses, &base_url);
        let disclosure = prepared.disclosure().clone();
        let mut consent =
            ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
        let authorization = prepared.authorize(&mut consent).unwrap();
        assert!(
            prepared.execute(authorization).is_err(),
            "revision wire variant {label} was accepted"
        );
        assert!(requests.recv().is_ok());
    }
}

#[cfg(feature = "model-transport")]
#[test]
fn one_invalid_revision_group_rejects_the_entire_local_proposal() {
    let mut wire: serde_json::Value = serde_json::from_str(&valid_revision_response()).unwrap();
    let source = revision_fixture().0;
    let source = source.outbound_text().unwrap();
    let start = source.find("title: old").unwrap() as u64;
    let end = start + "title: old".len() as u64;
    wire["groups"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "rationale": "This second change is deliberately invalid.",
            "edits": [{
                "range": {"start": start, "end": end},
                "expected_source": "not the reviewed bytes",
                "replacement": "title: new"
            }]
        }));

    let (base_url, requests, _loop_guard) =
        one_shot_server(Provider::OpenAiResponses, wire.to_string());
    let prepared = prepared_revision_for_test(Provider::OpenAiResponses, &base_url);
    let disclosure = prepared.disclosure().clone();
    let mut consent =
        ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
    let authorization = prepared.authorize(&mut consent).unwrap();
    assert!(prepared.execute(authorization).is_err());
    assert!(requests.recv().is_ok());
}

#[cfg(feature = "model-transport")]
#[test]
fn metadata_only_digest_frames_canonically_across_review_and_revision() {
    let package = doc_review::SkillPackage::new(
        vec![
            doc_review::SkillPackageFile::text("SKILL.md", "entrypoint", "entrypoint").unwrap(),
            doc_review::SkillPackageFile::binary_metadata(
                "assets/blob.bin",
                9,
                "AB".repeat(32),
                "binary default",
            )
            .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let request =
        doc_review::ReviewRequest::agent_skill(package, doc_review::SourceSnapshot::default())
            .unwrap();
    let provider = document_agent_skill_request(&request).unwrap();
    assert_eq!(
        request.outbound_bytes().expect("frame the package"),
        provider.framed_payload()
    );
    let expected_sha256 = crate::hex::sha256(&provider.framed_payload());
    let output = empty_review_output(&request);
    let prepared = prepared_revision_from_parts(
        Provider::OpenAiResponses,
        "http://127.0.0.1:1/v1/",
        request,
        output,
        RevisionAnswers::empty(),
    );
    let payload: serde_json::Value = serde_json::from_str(prepared.payload()).unwrap();
    assert_eq!(
        payload["package_sha256"],
        serde_json::json!(expected_sha256)
    );
}

#[test]
fn revision_question_coverage_normalizes_change_ids_to_local_order() {
    let (request, output, answers) = revision_fixture();
    let question_ids = answers
        .validate_against(&output)
        .unwrap()
        .into_iter()
        .map(|record| record.question_id)
        .collect::<Vec<_>>();
    let source = request.outbound_text().unwrap();
    let title_start = source.find("title: old").unwrap() as u64;
    let body_start = source.find("old body").unwrap() as u64;
    let response = serde_json::json!({
        "schema_version": "revision-v1",
        "groups": [
            {
                "rationale": "Update the title.",
                "edits": [{
                    "range": {"start": title_start, "end": title_start + "title: old".len() as u64},
                    "expected_source": "title: old",
                    "replacement": "title: new"
                }]
            },
            {
                "rationale": "Update the body.",
                "edits": [{
                    "range": {"start": body_start, "end": body_start + "old body".len() as u64},
                    "expected_source": "old body",
                    "replacement": "new body"
                }]
            }
        ],
        "question_coverage": [
            {"question_index": 0, "question_id": question_ids[0], "status": {"kind": "represented", "change_ids": [1, 0]}},
            {"question_index": 1, "question_id": question_ids[1], "status": {"kind": "intentionally_omitted", "reason": "No rollout change was requested."}},
            {"question_index": 2, "question_id": question_ids[2], "status": {"kind": "not_addressed"}}
        ]
    })
    .to_string();

    let result = decode_revision_capture(&request, &output, &answers, &response).unwrap();
    assert!(matches!(
        result.question_coverage()[0].status(),
        RevisionQuestionCoverageStatus::Represented { change_ids }
            if change_ids == &vec![ChangeId(0), ChangeId(1)]
    ));
}

#[cfg(feature = "model-transport")]
#[test]
fn review_v1_schema_remains_separate_from_revision_groups_and_coverage() {
    let request = revision_fixture().0;
    let schema = domain_review_schema(&request);
    assert_eq!(
        schema["properties"]["schema_version"]["enum"],
        serde_json::json!([doc_review::REVIEW_SCHEMA_VERSION])
    );
    assert!(schema["properties"].get("groups").is_none());
    assert!(schema["properties"].get("question_coverage").is_none());
}

#[test]
fn every_shared_delivery_kind_keeps_its_revision_copy_and_code() {
    for (error, code, expected) in [
        (
            ModelCallError::Cancelled,
            "cancelled",
            "Revision request was cancelled",
        ),
        (
            ModelCallError::Timeout,
            "timeout",
            "Revision request timed out",
        ),
        (
            ModelCallError::TransportUnavailable,
            "transport_unavailable",
            "Revision transport could not start",
        ),
        (
            ModelCallError::RequestFailed {
                hint: "the endpoint rejected the request",
            },
            "request_failed",
            "Revision provider request failed; the endpoint rejected the request",
        ),
        (
            ModelCallError::MissingResponseText,
            "missing_response_text",
            "Revision provider returned no response text",
        ),
        (
            ModelCallError::ResponseTooLarge {
                byte_size: 10,
                limit: 4,
            },
            "response_too_large",
            "Revision provider response exceeded its bound",
        ),
    ] {
        let direct = RevisionError::Call(error);
        assert_eq!(direct.to_string(), expected);
        assert_eq!(direct.code(), code);
        #[cfg(feature = "model-transport")]
        {
            let mapped = revision_exchange_error(error.into());
            assert_eq!(mapped.to_string(), expected);
            assert_eq!(mapped.code(), code);
        }
    }
    #[cfg(feature = "model-transport")]
    {
        let mapped = revision_exchange_error(ExchangeError::MalformedResponse);
        assert_eq!(mapped.code(), "malformed_response");
        assert_eq!(
            mapped.to_string(),
            "Revision provider response did not match revision-v1"
        );
    }
    assert_eq!(RevisionError::RequestTooLarge.code(), "request_too_large");
    assert_eq!(
        RevisionError::MalformedResponse.code(),
        "malformed_response"
    );
    assert_eq!(
        RevisionError::MalformedResponse.to_string(),
        "Revision provider response did not match revision-v1"
    );
}
