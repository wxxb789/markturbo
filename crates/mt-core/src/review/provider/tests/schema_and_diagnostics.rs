use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::credentials::CredentialVault;
#[cfg(feature = "model-transport")]
use crate::model::transport::ExchangeError;
use crate::model::{ConsentCapability, EndpointIdentity, ModelCallError, Provider};
use crate::review as doc_review;
#[cfg(feature = "model-transport")]
use crate::review::provider::execute::{REVIEW_SYSTEM_PROMPT, review_exchange_error};
#[cfg(feature = "model-transport")]
use crate::review::provider::schema::{domain_review_schema, provider_review_schema};
#[cfg(feature = "model-transport")]
use crate::review::provider::test_helpers::contains_key;
use crate::review::provider::test_helpers::{empty_store, settings};
use crate::review::provider::{
    PreparedReview, ReviewDecodeError, ReviewError, ReviewLanguage, ReviewMetadata,
};
use crate::settings::SettingsData;

#[test]
fn review_model_precedence_ignores_the_unsupported_review_only_environment_variable() {
    let base_url = "http://127.0.0.1:1/v1/";
    let mut settings = settings(Provider::OpenAiChat, base_url);
    settings.model_name.clear();
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "secret".to_owned(),
        )
        .unwrap();

    let prepared =
        PreparedReview::from_settings_using_environment(&settings, &vault, |name| match name {
            "MARKTURBO_REVIEW_MODEL" => Some("unsupported-review-model".to_owned()),
            "MARKTURBO_TRANSLATE_MODEL" => Some("legacy-model".to_owned()),
            _ => None,
        })
        .unwrap();

    assert_eq!(prepared.model_config().model(), "legacy-model");
}

#[cfg(feature = "model-transport")]
#[test]
fn selection_schema_requires_absolute_document_byte_anchors() {
    let source = "before\nselected\nafter";
    let start = source.find("selected").unwrap() as u64;
    let end = start + "selected".len() as u64;
    let request = doc_review::ReviewRequest::selection(
        doc_review::ArtifactLens::Prompt,
        source,
        doc_review::ByteRange::new(start, end).unwrap(),
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();

    let schema = domain_review_schema(&request);
    let text = schema.to_string();
    let findings = schema["properties"]["findings"]["items"]["anyOf"]
        .as_array()
        .expect("finding schema branches");
    let source_finding = &findings[0];
    let inference_finding = &findings[1];

    assert!(!text.contains("line_range"));
    assert!(!text.contains("document_wide"));
    assert!(!text.contains("agent_skill_file"));
    assert_eq!(
        source_finding["properties"]["kind"]["enum"],
        serde_json::json!(["source", "source_statement"])
    );
    assert_eq!(
        source_finding["properties"]["anchor"]["properties"]["kind"]["enum"],
        serde_json::json!(["document_quote"])
    );
    assert_eq!(
        inference_finding["properties"]["kind"]["enum"],
        serde_json::json!(["inference"])
    );
    assert_eq!(
        inference_finding["properties"]["anchor"]["properties"]["kind"]["enum"],
        serde_json::json!(["document_quote"])
    );
    assert_eq!(
        schema["properties"]["scope"]["properties"]["range"]["properties"]["start"]["enum"],
        serde_json::json!([start])
    );
    assert_eq!(
        schema["properties"]["scope"]["properties"]["range"]["properties"]["end"]["enum"],
        serde_json::json!([end])
    );
}

#[cfg(feature = "model-transport")]
#[test]
fn document_wide_schema_is_available_only_to_inference_findings() {
    let request = doc_review::ReviewRequest::document(
        doc_review::ArtifactLens::Prompt,
        "source",
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();

    let schema = domain_review_schema(&request);
    let findings = schema["properties"]["findings"]["items"]["anyOf"]
        .as_array()
        .expect("finding schema branches");
    let source_anchor = &findings[0]["properties"]["anchor"];
    let inference_anchor = &findings[1]["properties"]["anchor"];

    assert_eq!(
        source_anchor["properties"]["kind"]["enum"],
        serde_json::json!(["document_quote"])
    );
    assert_eq!(
        inference_anchor["anyOf"][0]["properties"]["kind"]["enum"],
        serde_json::json!(["document_quote"])
    );
    assert_eq!(
        inference_anchor["anyOf"][1]["properties"]["kind"]["enum"],
        serde_json::json!(["document_wide"])
    );
}

#[cfg(feature = "model-transport")]
#[test]
fn agent_skill_schema_uses_file_quotes_for_source_and_inference_findings() {
    let package = doc_review::SkillPackage::new(
        vec![doc_review::SkillPackageFile::text("SKILL.md", "source", "entry").unwrap()],
        Vec::new(),
    )
    .unwrap();
    let request =
        doc_review::ReviewRequest::agent_skill(package, doc_review::SourceSnapshot::default())
            .unwrap();

    let schema = domain_review_schema(&request);
    let findings = schema["properties"]["findings"]["items"]["anyOf"]
        .as_array()
        .expect("finding schema branches");
    for finding in findings {
        assert_eq!(
            finding["properties"]["anchor"]["properties"]["kind"]["enum"],
            serde_json::json!(["agent_skill_file_quote"])
        );
    }
}

#[cfg(feature = "model-transport")]
#[test]
fn review_schema_contains_structured_output_bounds() {
    let request = doc_review::ReviewRequest::document(
        doc_review::ArtifactLens::Prompt,
        "source",
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    let schema = domain_review_schema(&request);
    let findings = schema["properties"]["findings"]["items"]["anyOf"]
        .as_array()
        .expect("finding schema branches");

    assert_eq!(
        schema["properties"]["findings"]["maxItems"],
        serde_json::json!(doc_review::MAX_REVIEW_FINDINGS)
    );
    assert_eq!(
        findings[0]["properties"]["text"]["maxLength"],
        serde_json::json!(doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES)
    );
    assert_eq!(
        findings[0]["properties"]["anchor"]["properties"]["quote"]["maxLength"],
        serde_json::json!(doc_review::MAX_REVIEW_SOURCE_QUOTE_BYTES)
    );
    assert_eq!(
        schema["properties"]["understood_intent"]["properties"]["relevant_context"]["maxItems"],
        serde_json::json!(doc_review::MAX_REVIEW_INTENT_LIST_ENTRIES)
    );
    assert_eq!(
        schema["properties"]["understood_intent"]["properties"]["relevant_context"]["items"]["maxLength"],
        serde_json::json!(doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES)
    );
    assert_eq!(
        schema["properties"]["clarification_questions"]["items"]["properties"]["question"]["maxLength"],
        serde_json::json!(doc_review::MAX_REVIEW_GENERATED_TEXT_BYTES)
    );
}

#[cfg(feature = "model-transport")]
#[test]
fn anthropic_schema_omits_unsupported_constraints_but_keeps_structure() {
    let request = doc_review::ReviewRequest::document(
        doc_review::ArtifactLens::Prompt,
        "source",
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    let schema = provider_review_schema(&request, Provider::AnthropicMessages);
    let openai_schema = provider_review_schema(&request, Provider::OpenAiChat);
    assert!(contains_key(&openai_schema, "maxLength"));
    assert!(contains_key(&openai_schema, "maxItems"));

    for unsupported in ["minLength", "maxLength", "maxItems"] {
        assert!(
            !contains_key(&schema, unsupported),
            "Anthropic schema retained unsupported keyword {unsupported}"
        );
    }
    assert_eq!(schema["additionalProperties"], serde_json::json!(false));
    assert!(schema["required"].as_array().is_some());
    assert_eq!(
        schema["properties"]["schema_version"]["enum"],
        serde_json::json!([doc_review::REVIEW_SCHEMA_VERSION])
    );
    assert_eq!(
        schema["properties"]["findings"]["items"]["anyOf"][0]["properties"]["kind"]["enum"],
        serde_json::json!(["source", "source_statement"])
    );
}

#[cfg(feature = "model-transport")]
#[test]
fn system_prompt_reserves_source_labels_for_locally_recovered_quotes() {
    assert!(REVIEW_SYSTEM_PROMPT
        .contains("Source and source_statement finding text is replaced locally by the recovered frozen-source quote"));
    assert!(REVIEW_SYSTEM_PROMPT
        .contains("put every interpretation, summary, implication, or claim that extends beyond that quote in an inference finding"));
    assert!(
        REVIEW_SYSTEM_PROMPT.contains("Use `document_wide` only for a whole-document inference")
    );
}

#[test]
fn canonical_output_decode_is_strict_and_selection_anchors_are_absolute() {
    let source = "before\nselected\nafter";
    let start = source.find("selected").unwrap() as u64;
    let end = start + "selected".len() as u64;
    let request = doc_review::ReviewRequest::selection(
        doc_review::ArtifactLens::Prompt,
        source,
        doc_review::ByteRange::new(start, end).unwrap(),
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    let mut value = serde_json::json!({
        "schema_version": doc_review::REVIEW_SCHEMA_VERSION,
        "scope": {
            "kind": "selection",
            "range": {"start": start, "end": end},
            "missing_context": true
        },
        "understood_intent": {
            "stated_goal": "goal",
            "relevant_context": [],
            "constraints": [],
            "non_goals": [],
            "expected_deliverable": "deliverable",
            "success_evidence": [],
            "inferred_assumptions": [],
            "unresolved_decisions": []
        },
        "findings": [{
            "kind": "source",
            "text": "selected source",
            "anchor": {
                "kind": "document_quote",
                "quote": "selected"
            }
        }],
        "clarification_questions": []
    });
    assert!(doc_review::ReviewModelOutput::decode(&value.to_string(), &request).is_ok());
    value["unexpected"] = serde_json::json!(true);
    assert!(doc_review::ReviewModelOutput::decode(&value.to_string(), &request).is_err());
    value.as_object_mut().unwrap().remove("unexpected");
    value["findings"][0]["anchor"]["quote"] = serde_json::json!("before");
    assert!(doc_review::ReviewModelOutput::decode(&value.to_string(), &request).is_err());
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
fn cancellation_is_observed_before_transport_starts() {
    let base_url = "http://127.0.0.1:1/v1/";
    let settings = settings(Provider::OpenAiChat, base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, Some(base_url)).unwrap();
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
    let cancelled = AtomicBool::new(true);
    let error = prepared
        .execute_with(authorization, &cancelled, Duration::from_secs(1))
        .unwrap_err();
    assert!(matches!(
        error,
        ReviewError::Call {
            error: ModelCallError::Cancelled,
            ..
        }
    ));
}

#[cfg(feature = "model-transport")]
#[test]
fn cancellation_precedes_missing_text_and_oversize_review_errors() {
    let endpoint =
        EndpointIdentity::parse(Provider::OpenAiChat, Some("http://127.0.0.1:1/v1/")).unwrap();
    let cancelled = AtomicBool::new(true);
    for error in [
        ExchangeError::Call(ModelCallError::MissingResponseText),
        ExchangeError::Call(ModelCallError::ResponseTooLarge {
            byte_size: 10,
            limit: 4,
        }),
    ] {
        assert!(matches!(
            review_exchange_error(Provider::OpenAiChat, &endpoint, &cancelled, error),
            ReviewError::Call {
                error: ModelCallError::Cancelled,
                ..
            }
        ));
    }
    let active = AtomicBool::new(false);
    assert!(matches!(
        review_exchange_error(
            Provider::OpenAiChat,
            &endpoint,
            &active,
            ExchangeError::Call(ModelCallError::MissingResponseText)
        ),
        ReviewError::Call {
            error: ModelCallError::MissingResponseText,
            ..
        }
    ));
    assert!(matches!(
        review_exchange_error(
            Provider::OpenAiChat,
            &endpoint,
            &active,
            ExchangeError::Call(ModelCallError::ResponseTooLarge {
                byte_size: 10,
                limit: 4,
            })
        ),
        ReviewError::Call {
            error: ModelCallError::ResponseTooLarge { .. },
            ..
        }
    ));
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
fn prepared_document_review_debug_redacts_document_source() {
    let secret_source = "do not log this source body";
    let request = doc_review::ReviewRequest::document(
        doc_review::ArtifactLens::Prompt,
        secret_source,
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    let base_url = "http://127.0.0.1:1/v1/";
    let settings = settings(Provider::OpenAiResponses, base_url);
    let vault = CredentialVault::with_store(empty_store());
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, Some(base_url)).unwrap();
    vault
        .replace_session(
            endpoint.credential_target().to_string(),
            "review-test-secret".to_owned(),
        )
        .unwrap();
    let prepared = PreparedReview::from_settings(&settings, &vault)
        .unwrap()
        .bind_document_request(request, ReviewLanguage::English)
        .unwrap();

    let debug = format!("{prepared:?}");

    assert!(!debug.contains(secret_source));
    assert!(!debug.contains("review-test-secret"));
    assert!(debug.contains("scope"));
}

#[test]
fn decode_failures_map_to_three_content_free_classes() {
    use doc_review::{ReviewDecodeError as Domain, ReviewValidationError as Validation};

    let request = doc_review::ReviewRequest::document(
        doc_review::ArtifactLens::Prompt,
        "source body",
        doc_review::SourceSnapshot::default(),
    )
    .unwrap();
    assert_eq!(
        doc_review::ReviewModelOutput::decode_json("{\"schema_version\":}", &request).unwrap_err(),
        Domain::Serde(serde_json::error::Category::Syntax)
    );
    assert_eq!(
        doc_review::ReviewModelOutput::decode_json("{\"schema_version\"", &request).unwrap_err(),
        Domain::Serde(serde_json::error::Category::Eof)
    );
    assert_eq!(
        doc_review::ReviewModelOutput::decode_json("{}", &request).unwrap_err(),
        Domain::Serde(serde_json::error::Category::Data)
    );
    for syntax in [
        serde_json::error::Category::Syntax,
        serde_json::error::Category::Eof,
    ] {
        assert_eq!(
            ReviewDecodeError::from_domain(Domain::Serde(syntax)),
            ReviewDecodeError::InvalidJson
        );
    }
    assert_eq!(
        ReviewDecodeError::from_domain(Domain::Serde(serde_json::error::Category::Data)),
        ReviewDecodeError::InvalidShape
    );
    for anchor in [
        Validation::AnchorOutsideSelection,
        Validation::AnchorOutsideSource,
        Validation::AnchorQuoteAbsent,
        Validation::AnchorQuoteAmbiguous,
        Validation::SourceFindingRequiresQuote,
        Validation::AnchorPathNotInPackage("SKILL.md".to_owned()),
        Validation::AnchorPathNotNormalized,
    ] {
        assert_eq!(
            ReviewDecodeError::from_domain(Domain::Validation(anchor)),
            ReviewDecodeError::InvalidAnchor
        );
    }
    for shape in [
        Validation::EmptyText("finding.text"),
        Validation::InvalidResultState,
        Validation::UnsupportedSchemaVersion("review-v2".to_owned()),
    ] {
        assert_eq!(
            ReviewDecodeError::from_domain(Domain::Validation(shape)),
            ReviewDecodeError::InvalidShape
        );
    }
}

#[test]
fn every_shared_delivery_kind_keeps_its_review_copy_and_code() {
    let provider = Provider::OpenAiChat;
    let endpoint = EndpointIdentity::parse(provider, Some("http://127.0.0.1:1/v1/")).unwrap();
    let identity = endpoint.normalized_identity();
    let call = |error| ReviewError::Call {
        provider,
        endpoint: endpoint.clone(),
        error,
    };
    for (error, code, expected) in [
        (
            ModelCallError::Cancelled,
            "cancelled",
            format!("{provider} Review request to {identity} was cancelled."),
        ),
        (
            ModelCallError::Timeout,
            "timeout",
            format!("{provider} Review request to {identity} timed out."),
        ),
        (
            ModelCallError::TransportUnavailable,
            "transport_unavailable",
            format!(
                "{provider} Review transport for {identity} could not start; verify the local TLS and network configuration."
            ),
        ),
        (
            ModelCallError::RequestFailed {
                hint: "the endpoint rejected the request",
            },
            "request_failed",
            format!(
                "{provider} Review request to {identity} failed: the endpoint rejected the request"
            ),
        ),
        (
            ModelCallError::MissingResponseText,
            "missing_response_text",
            format!(
                "{provider} at {identity} returned no Review text; verify the model and wire format."
            ),
        ),
        (
            ModelCallError::ResponseTooLarge {
                byte_size: 10,
                limit: 4,
            },
            "response_too_large",
            format!(
                "{provider} at {identity} returned 10 decoded Review bytes, over the 4-byte response limit."
            ),
        ),
    ] {
        assert_eq!(call(error).to_string(), expected);
        assert_eq!(call(error).code(), code);
        #[cfg(feature = "model-transport")]
        {
            let mapped =
                review_exchange_error(provider, &endpoint, &AtomicBool::new(false), error.into());
            assert_eq!(mapped.to_string(), expected);
            assert_eq!(mapped.code(), code);
        }
    }
    #[cfg(feature = "model-transport")]
    {
        let malformed = review_exchange_error(
            provider,
            &endpoint,
            &AtomicBool::new(false),
            ExchangeError::MalformedResponse,
        );
        assert_eq!(malformed.code(), "malformed_response");
        assert_eq!(
            malformed.to_string(),
            format!(
                "{provider} at {identity} returned a malformed Review response: response did not match the Review schema or limits."
            )
        );
    }
}
