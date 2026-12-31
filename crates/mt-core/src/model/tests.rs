use super::*;

fn endpoint(provider: Provider, raw: &str) -> EndpointIdentity {
    EndpointIdentity::parse(provider, Some(raw)).unwrap()
}

fn revision_disclosure(
    endpoint: EndpointIdentity,
    source_scope: OutboundScope,
    review_context_digest: [u8; 32],
    answers_digest: [u8; 32],
) -> ModelRequestDisclosure {
    ModelRequestDisclosure::revision_with_details(
        endpoint,
        source_scope,
        RevisionRequestBinding::new(
            [9; 32],
            7,
            11,
            [8; 32],
            review_context_digest,
            answers_digest,
        ),
        RevisionDisclosureDetails::new(128, 64, 2),
    )
}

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
