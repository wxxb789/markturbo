use super::*;

mod agent_skill;
mod consent;

pub(super) fn endpoint(provider: Provider, raw: &str) -> EndpointIdentity {
    EndpointIdentity::parse(provider, Some(raw)).unwrap()
}

pub(super) fn revision_disclosure(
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
