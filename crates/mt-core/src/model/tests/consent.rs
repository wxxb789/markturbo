use super::super::*;
use super::{endpoint, revision_disclosure};

#[test]
fn consent_is_bound_to_operation_endpoint_and_scope_then_consumed() {
    let default_endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, None).unwrap();
    let scope = OutboundScope::selection(8);
    let disclosure = ModelRequestDisclosure::new(
        ModelOperation::Review,
        default_endpoint.clone(),
        scope.clone(),
    );
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);

    let authorization = consent.authorize(&disclosure).unwrap();
    assert!(authorization.matches(&disclosure));
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Consumed)
    ));

    let mismatches = [
        ModelRequestDisclosure::new(
            ModelOperation::Translation,
            default_endpoint.clone(),
            scope.clone(),
        ),
        ModelRequestDisclosure::new(
            ModelOperation::Review,
            endpoint(Provider::OpenAiResponses, "https://proxy.example/v1/"),
            scope.clone(),
        ),
        ModelRequestDisclosure::new(
            ModelOperation::Review,
            default_endpoint,
            OutboundScope::selection(8),
        ),
    ];
    for mismatch in mismatches {
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        assert!(matches!(
            consent.authorize(&mismatch),
            Err(ConsentError::Mismatch)
        ));
        assert!(matches!(
            consent.authorize(&disclosure),
            Err(ConsentError::Consumed)
        ));
    }
}

#[test]
fn cancellation_never_authorizes_a_request() {
    let disclosure = ModelRequestDisclosure::new(
        ModelOperation::Translation,
        EndpointIdentity::parse(Provider::AnthropicMessages, None).unwrap(),
        OutboundScope::document(42),
    );
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Cancel);
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Cancelled)
    ));
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Consumed)
    ));
}

#[test]
fn effective_context_scope_names_sources_and_has_a_distinct_binding() {
    let scope = OutboundScope::document_with_effective_agent_context(
        100,
        [
            " workspace AGENTS.md ",
            "global AGENTS.md",
            "workspace AGENTS.md",
        ],
    )
    .unwrap();
    assert_eq!(
        scope.kind(),
        OutboundScopeKind::DocumentWithEffectiveAgentContext
    );
    assert_eq!(
        scope.effective_context_sources(),
        &["global AGENTS.md", "workspace AGENTS.md"]
    );
    assert_ne!(scope, OutboundScope::document(100));
}

#[test]
fn review_cannot_authorize_unbound_effective_agent_context() {
    let scope = OutboundScope::document_with_effective_agent_context(4, ["AGENTS.md"]).unwrap();
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, None).unwrap();
    assert_eq!(
        ModelRequestDisclosure::try_new(ModelOperation::Review, endpoint.clone(), scope.clone()),
        Err(ModelRequestDisclosureError::ReviewEffectiveAgentContext)
    );

    let disclosure = ModelRequestDisclosure::new(ModelOperation::Review, endpoint, scope);
    assert!(!disclosure.is_review_scope_allowed());
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Rejected(
            ModelRequestDisclosureError::ReviewEffectiveAgentContext
        ))
    ));
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Consumed)
    ));

    let translation = ModelRequestDisclosure::new(
        ModelOperation::Translation,
        disclosure.endpoint().clone(),
        disclosure.scope().clone(),
    );
    let mut translation_consent =
        ConsentCapability::from_decision(&translation, ConsentDecision::Approve);
    assert!(translation_consent.authorize(&translation).is_ok());
}

#[test]
fn frozen_context_review_binds_digest_even_with_the_same_scope_identity() {
    let named = OutboundScope::document_with_effective_agent_context(4, ["AGENTS.md"]).unwrap();
    let first = named.clone().bind_effective_context_request([1; 32]);
    let changed = named.bind_effective_context_request([2; 32]);
    let endpoint = EndpointIdentity::parse(Provider::OpenAiResponses, None).unwrap();
    let disclosure =
        ModelRequestDisclosure::try_new(ModelOperation::Review, endpoint.clone(), first).unwrap();
    let different =
        ModelRequestDisclosure::try_new(ModelOperation::Review, endpoint, changed).unwrap();
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    assert_eq!(
        consent.authorize(&different).unwrap_err(),
        ConsentError::Mismatch
    );
    assert_eq!(
        consent.authorize(&disclosure).unwrap_err(),
        ConsentError::Consumed
    );
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    assert!(consent.authorize(&disclosure).unwrap().matches(&disclosure));
}

#[test]
fn review_consent_cannot_authorize_revision() {
    let endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let source_scope = OutboundScope::document(128);
    let review = ModelRequestDisclosure::new(
        ModelOperation::Review,
        endpoint.clone(),
        source_scope.clone(),
    );
    let revision = revision_disclosure(endpoint, source_scope, [1; 32], [2; 32]);

    let mut consent = ConsentCapability::from_decision(&review, ConsentDecision::Approve);
    assert!(matches!(
        consent.authorize(&revision),
        Err(ConsentError::Mismatch)
    ));
    assert!(matches!(
        consent.authorize(&review),
        Err(ConsentError::Consumed)
    ));
}

#[test]
fn revision_consent_is_fresh_and_one_shot() {
    let base_endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let revision = revision_disclosure(
        base_endpoint,
        OutboundScope::document(128),
        [1; 32],
        [2; 32],
    );

    let mut consent = ConsentCapability::from_decision(&revision, ConsentDecision::Approve);
    assert!(consent.authorize(&revision).is_ok());
    assert!(matches!(
        consent.authorize(&revision),
        Err(ConsentError::Consumed)
    ));

    let selection = revision_disclosure(
        endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/"),
        OutboundScope::selection(128),
        [1; 32],
        [2; 32],
    );
    let mut selection_consent =
        ConsentCapability::from_decision(&selection, ConsentDecision::Approve);
    assert!(selection_consent.authorize(&selection).is_ok());
}

#[test]
fn revision_without_complete_binding_is_rejected() {
    let disclosure = ModelRequestDisclosure::new(
        ModelOperation::Revision,
        endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/"),
        OutboundScope::document(128),
    );

    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Rejected(
            ModelRequestDisclosureError::RevisionMissingDigests
        ))
    ));
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Consumed)
    ));
}

#[test]
fn revision_without_disclosure_details_is_rejected() {
    let disclosure = ModelRequestDisclosure::revision(
        endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/"),
        OutboundScope::document(128),
        RevisionRequestBinding::new([1; 32], 7, 11, [2; 32], [3; 32], [4; 32]),
    );

    assert!(!disclosure.is_revision_scope_allowed());
    let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Rejected(
            ModelRequestDisclosureError::RevisionMissingDetails
        ))
    ));
    assert!(matches!(
        consent.authorize(&disclosure),
        Err(ConsentError::Consumed)
    ));
}

#[test]
fn revision_consent_rejects_endpoint_scope_and_digest_changes() {
    let base_endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let source_scope = OutboundScope::document(128);
    let expected = revision_disclosure(
        base_endpoint.clone(),
        source_scope.clone(),
        [1; 32],
        [2; 32],
    );
    let mismatches = [
        revision_disclosure(
            endpoint(Provider::OpenAiResponses, "https://proxy.example/v1/"),
            source_scope.clone(),
            [1; 32],
            [2; 32],
        ),
        revision_disclosure(
            base_endpoint.clone(),
            OutboundScope::selection(128),
            [1; 32],
            [2; 32],
        ),
        revision_disclosure(
            base_endpoint.clone(),
            source_scope.clone(),
            [3; 32],
            [2; 32],
        ),
        revision_disclosure(base_endpoint, source_scope, [1; 32], [4; 32]),
    ];

    for mismatch in mismatches {
        let mut consent = ConsentCapability::from_decision(&expected, ConsentDecision::Approve);
        assert!(matches!(
            consent.authorize(&mismatch),
            Err(ConsentError::Mismatch)
        ));
        assert!(matches!(
            consent.authorize(&expected),
            Err(ConsentError::Consumed)
        ));
    }
}

#[test]
fn revision_consent_rejects_source_snapshot_and_lens_binding_changes() {
    let endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let scope = OutboundScope::document(128);
    let expected_binding = RevisionRequestBinding::new([1; 32], 7, 11, [4; 32], [2; 32], [3; 32]);
    let details = RevisionDisclosureDetails::new(128, 64, 2);
    let expected = ModelRequestDisclosure::revision_with_details(
        endpoint.clone(),
        scope.clone(),
        expected_binding,
        details,
    );
    let mismatches = [
        RevisionRequestBinding::new([9; 32], 7, 11, [4; 32], [2; 32], [3; 32]),
        RevisionRequestBinding::new([1; 32], 8, 11, [4; 32], [2; 32], [3; 32]),
        RevisionRequestBinding::new([1; 32], 7, 12, [4; 32], [2; 32], [3; 32]),
        RevisionRequestBinding::new([1; 32], 7, 11, [5; 32], [2; 32], [3; 32]),
        RevisionRequestBinding::new([1; 32], 7, 11, [4; 32], [6; 32], [3; 32]),
        RevisionRequestBinding::new([1; 32], 7, 11, [4; 32], [2; 32], [7; 32]),
    ];

    for binding in mismatches {
        let changed = ModelRequestDisclosure::revision_with_details(
            endpoint.clone(),
            scope.clone(),
            binding,
            details,
        );
        let mut consent = ConsentCapability::from_decision(&expected, ConsentDecision::Approve);
        assert!(matches!(
            consent.authorize(&changed),
            Err(ConsentError::Mismatch)
        ));
        assert!(matches!(
            consent.authorize(&expected),
            Err(ConsentError::Consumed)
        ));
    }
}

#[test]
fn revision_consent_rejects_block_scope() {
    let endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let revision = revision_disclosure(
        endpoint.clone(),
        OutboundScope::block(128),
        [1; 32],
        [2; 32],
    );
    assert_eq!(
        ModelRequestDisclosure::try_new(
            ModelOperation::Revision,
            endpoint,
            OutboundScope::block(128),
        ),
        Err(ModelRequestDisclosureError::RevisionScopeNotAllowed)
    );

    let mut consent = ConsentCapability::from_decision(&revision, ConsentDecision::Approve);
    assert!(matches!(
        consent.authorize(&revision),
        Err(ConsentError::Rejected(
            ModelRequestDisclosureError::RevisionScopeNotAllowed
        ))
    ));
    assert!(matches!(
        consent.authorize(&revision),
        Err(ConsentError::Consumed)
    ));
}

#[test]
fn revision_consent_cannot_expand_to_effective_agent_context() {
    let endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let scope =
        OutboundScope::document_with_effective_agent_context(128, ["workspace/AGENTS.md"]).unwrap();
    let revision = revision_disclosure(endpoint, scope, [1; 32], [2; 32]);

    assert!(
        !revision.is_revision_scope_allowed(),
        "Effective Agent Context must never be a Revision scope"
    );
    let mut consent = ConsentCapability::from_decision(&revision, ConsentDecision::Approve);
    assert!(matches!(
        consent.authorize(&revision),
        Err(ConsentError::Rejected(
            ModelRequestDisclosureError::RevisionEffectiveAgentContext
        ))
    ));
    assert!(matches!(
        consent.authorize(&revision),
        Err(ConsentError::Consumed)
    ));
}

#[test]
fn revision_consent_preserves_model_config_and_credential_identity() {
    let config = ModelConfig::new(
        Provider::OpenAiResponses,
        Some("revision-test-model"),
        Some("https://proxy.example/v1/"),
    )
    .unwrap();
    let config_before = config.clone();
    let endpoint = config.endpoint().clone();
    let credential_target_before = endpoint.credential_target();
    let revision = revision_disclosure(endpoint, OutboundScope::document(128), [1; 32], [2; 32]);

    let mut consent = ConsentCapability::from_decision(&revision, ConsentDecision::Approve);
    let authorization = consent.authorize(&revision).unwrap();
    assert!(authorization.matches(&revision));
    assert_eq!(config, config_before);
    assert_eq!(
        config.endpoint().credential_target(),
        credential_target_before
    );
}

#[test]
fn agent_skill_revision_requires_the_frozen_inventory_scope() {
    struct RecordingProviderAdapter {
        endpoint: EndpointIdentity,
        send_count: usize,
    }

    impl AgentSkillProviderAdapter for RecordingProviderAdapter {
        type Error = std::convert::Infallible;

        fn endpoint(&self) -> &EndpointIdentity {
            &self.endpoint
        }

        fn send(&mut self, _request: AgentSkillProviderRequest<'_>) -> Result<(), Self::Error> {
            self.send_count += 1;
            Ok(())
        }
    }

    let request = AgentSkillRequest::new(
        vec![
            AgentSkillRequestEntry::new("SKILL.md", "entrypoint", b"frozen skill source".to_vec())
                .unwrap(),
        ],
        Vec::new(),
    )
    .unwrap();
    let endpoint = endpoint(Provider::OpenAiResponses, "https://api.openai.com/v1/");
    let generic_revision = request.disclosure(ModelOperation::Revision, endpoint.clone());
    let mut generic_consent =
        ConsentCapability::from_decision(&generic_revision, ConsentDecision::Approve);
    assert!(matches!(
        generic_consent.authorize(&generic_revision),
        Err(ConsentError::Rejected(
            ModelRequestDisclosureError::RevisionMissingDigests
        ))
    ));
    let binding = RevisionRequestBinding::new([3; 32], 7, 11, [4; 32], [1; 32], [2; 32]);
    let inventory_scope = request.outbound_scope();
    let details = RevisionDisclosureDetails::new(0, 0, 0);
    let inventory_disclosure = request.revision_disclosure(endpoint.clone(), binding, details);
    assert_eq!(inventory_disclosure.scope(), &inventory_scope);
    assert_eq!(inventory_disclosure.revision_details(), Some(details));
    let mut consent =
        ConsentCapability::from_decision(&inventory_disclosure, ConsentDecision::Approve);
    let authorization = consent.authorize(&inventory_disclosure).unwrap();
    let mut adapter = RecordingProviderAdapter {
        endpoint: endpoint.clone(),
        send_count: 0,
    };
    assert_eq!(
        request.send_with(&inventory_disclosure, authorization, &mut adapter),
        Err(AgentSkillSendError::AuthorizationMismatch)
    );
    assert_eq!(adapter.send_count, 0);

    let broad_disclosure = ModelRequestDisclosure::revision_with_details(
        endpoint,
        OutboundScope::document(request.inventory().total_byte_size()),
        binding,
        RevisionDisclosureDetails::new(0, 0, 0),
    );
    let mut broad_consent =
        ConsentCapability::from_decision(&broad_disclosure, ConsentDecision::Approve);
    let broad_authorization = broad_consent.authorize(&broad_disclosure).unwrap();
    assert_eq!(
        request.send_with(&broad_disclosure, broad_authorization, &mut adapter),
        Err(AgentSkillSendError::AuthorizationMismatch)
    );
    assert_eq!(adapter.send_count, 0);
}
