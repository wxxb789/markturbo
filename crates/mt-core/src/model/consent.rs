use std::fmt;

use super::scope::{OutboundScope, ScopeBinding};
use super::{EndpointIdentity, ModelOperation};

/// Immutable identity for one Revision request.
///
/// Keeping all reviewed-source and answer digests together prevents a caller
/// from binding only the two model-context digests while silently changing the
/// source or artifact lens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RevisionRequestBinding {
    source_sha256: [u8; 32],
    source_revision: u64,
    source_generation: u64,
    artifact_lens_digest: [u8; 32],
    review_context_digest: [u8; 32],
    answers_digest: [u8; 32],
}

impl RevisionRequestBinding {
    pub const fn new(
        source_sha256: [u8; 32],
        source_revision: u64,
        source_generation: u64,
        artifact_lens_digest: [u8; 32],
        review_context_digest: [u8; 32],
        answers_digest: [u8; 32],
    ) -> Self {
        Self {
            source_sha256,
            source_revision,
            source_generation,
            artifact_lens_digest,
            review_context_digest,
            answers_digest,
        }
    }

    pub const fn source_sha256(&self) -> &[u8; 32] {
        &self.source_sha256
    }

    pub const fn source_revision(&self) -> u64 {
        self.source_revision
    }

    pub const fn source_generation(&self) -> u64 {
        self.source_generation
    }

    pub const fn artifact_lens_digest(&self) -> &[u8; 32] {
        &self.artifact_lens_digest
    }

    pub const fn review_context_digest(&self) -> &[u8; 32] {
        &self.review_context_digest
    }

    pub const fn answers_digest(&self) -> &[u8; 32] {
        &self.answers_digest
    }
}

/// Displayed Review-context and answer sizes for a Revision disclosure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevisionDisclosureDetails {
    review_context_bytes: u64,
    answers_bytes: u64,
    answer_count: u32,
}

impl RevisionDisclosureDetails {
    pub const fn new(review_context_bytes: u64, answers_bytes: u64, answer_count: u32) -> Self {
        Self {
            review_context_bytes,
            answers_bytes,
            answer_count,
        }
    }

    pub const fn review_context_bytes(self) -> u64 {
        self.review_context_bytes
    }

    pub const fn answers_bytes(self) -> u64 {
        self.answers_bytes
    }

    pub const fn answer_count(self) -> u32 {
        self.answer_count
    }
}

/// Everything the user must inspect before one model request can be authorized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRequestDisclosure {
    operation: ModelOperation,
    endpoint: EndpointIdentity,
    scope: OutboundScope,
    revision_binding: Option<RevisionRequestBinding>,
    revision_details: Option<RevisionDisclosureDetails>,
}

impl ModelRequestDisclosure {
    pub const fn new(
        operation: ModelOperation,
        endpoint: EndpointIdentity,
        scope: OutboundScope,
    ) -> Self {
        Self {
            operation,
            endpoint,
            scope,
            revision_binding: None,
            revision_details: None,
        }
    }

    /// Compatibility constructor that deliberately omits displayed Review
    /// context and answer sizes; never authorizable (use
    /// [`Self::revision_with_details`] for real requests).
    pub fn revision(
        endpoint: EndpointIdentity,
        scope: OutboundScope,
        binding: RevisionRequestBinding,
    ) -> Self {
        Self {
            operation: ModelOperation::Revision,
            endpoint,
            scope,
            revision_binding: Some(binding),
            revision_details: None,
        }
    }

    pub fn revision_with_details(
        endpoint: EndpointIdentity,
        scope: OutboundScope,
        binding: RevisionRequestBinding,
        details: RevisionDisclosureDetails,
    ) -> Self {
        Self {
            operation: ModelOperation::Revision,
            endpoint,
            scope,
            revision_binding: Some(binding),
            revision_details: Some(details),
        }
    }

    /// Fallible constructor for Review and Translation callers. Revision must
    /// use [`Self::revision_with_details`] because consent requires its
    /// complete typed binding and disclosure details.
    pub fn try_new(
        operation: ModelOperation,
        endpoint: EndpointIdentity,
        scope: OutboundScope,
    ) -> Result<Self, ModelRequestDisclosureError> {
        let disclosure = Self::new(operation, endpoint, scope);
        if let Some(error) = disclosure.rejection_error() {
            return Err(error);
        }
        Ok(disclosure)
    }

    pub const fn operation(&self) -> ModelOperation {
        self.operation
    }

    pub fn endpoint(&self) -> &EndpointIdentity {
        &self.endpoint
    }

    pub fn scope(&self) -> &OutboundScope {
        &self.scope
    }

    pub fn revision_binding(&self) -> Option<&RevisionRequestBinding> {
        self.revision_binding.as_ref()
    }

    pub const fn revision_details(&self) -> Option<RevisionDisclosureDetails> {
        self.revision_details
    }

    pub fn review_context_digest(&self) -> Option<&[u8; 32]> {
        self.revision_binding
            .as_ref()
            .map(RevisionRequestBinding::review_context_digest)
    }

    pub fn answers_digest(&self) -> Option<&[u8; 32]> {
        self.revision_binding
            .as_ref()
            .map(RevisionRequestBinding::answers_digest)
    }

    pub const fn is_review_scope_allowed(&self) -> bool {
        match self.operation {
            ModelOperation::Review => self.scope.permits_review(),
            ModelOperation::Revision => false,
            ModelOperation::Translation => true,
        }
    }

    pub const fn is_revision_scope_allowed(&self) -> bool {
        matches!(self.operation, ModelOperation::Revision)
            && self.scope.permits_revision()
            && self.scope.permits_review()
            && self.revision_binding.is_some()
            && self.revision_details.is_some()
    }

    pub const fn is_scope_allowed(&self) -> bool {
        match self.operation {
            ModelOperation::Review => self.scope.permits_review(),
            ModelOperation::Revision => self.is_revision_scope_allowed(),
            ModelOperation::Translation => true,
        }
    }

    pub const fn protocol_framing_crosses_boundary(&self) -> bool {
        true
    }

    pub const fn disclosed_source_content_crosses_boundary(&self) -> bool {
        true
    }

    fn binding(&self) -> RequestBinding {
        RequestBinding {
            operation: self.operation,
            endpoint: self.endpoint.clone(),
            scope: self.scope.scope_binding().clone(),
            revision_binding: self.revision_binding,
            revision_details: self.revision_details,
            review_request_digest: self.scope.review_request_digest(),
        }
    }

    fn rejection_error(&self) -> Option<ModelRequestDisclosureError> {
        match self.operation {
            ModelOperation::Review if !self.scope.permits_review() => {
                Some(ModelRequestDisclosureError::ReviewEffectiveAgentContext)
            }
            ModelOperation::Revision if !self.scope.permits_review() => {
                Some(ModelRequestDisclosureError::RevisionEffectiveAgentContext)
            }
            ModelOperation::Revision if !self.scope.permits_revision() => {
                Some(ModelRequestDisclosureError::RevisionScopeNotAllowed)
            }
            ModelOperation::Revision if self.revision_binding.is_none() => {
                Some(ModelRequestDisclosureError::RevisionMissingDigests)
            }
            ModelOperation::Revision if self.revision_details.is_none() => {
                Some(ModelRequestDisclosureError::RevisionMissingDetails)
            }
            ModelOperation::Review | ModelOperation::Revision | ModelOperation::Translation => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRequestDisclosureError {
    ReviewEffectiveAgentContext,
    RevisionEffectiveAgentContext,
    RevisionScopeNotAllowed,
    RevisionMissingDigests,
    RevisionMissingDetails,
}

impl fmt::Display for ModelRequestDisclosureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReviewEffectiveAgentContext => formatter.write_str(
                "Review effective context must be bound to a frozen selected-source request",
            ),
            Self::RevisionEffectiveAgentContext => {
                formatter.write_str("Revision does not resend Effective Agent Context sources")
            }
            Self::RevisionScopeNotAllowed => formatter.write_str(
                "Revision scope must be a document, selection, or frozen Agent Skill package",
            ),
            Self::RevisionMissingDigests => formatter
                .write_str("Revision consent requires a complete source and Review binding"),
            Self::RevisionMissingDetails => formatter.write_str(
                "Revision consent requires displayed Review context and answer disclosure details",
            ),
        }
    }
}

impl std::error::Error for ModelRequestDisclosureError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentDecision {
    Approve,
    Cancel,
}

#[derive(Clone, PartialEq, Eq)]
struct RequestBinding {
    operation: ModelOperation,
    endpoint: EndpointIdentity,
    scope: ScopeBinding,
    revision_binding: Option<RevisionRequestBinding>,
    revision_details: Option<RevisionDisclosureDetails>,
    review_request_digest: Option<[u8; 32]>,
}

impl RequestBinding {
    fn matches(&self, request: &ModelRequestDisclosure) -> bool {
        self.operation == request.operation
            && self.endpoint == request.endpoint
            && &self.scope == request.scope.scope_binding()
            && self.revision_binding == request.revision_binding
            && self.revision_details == request.revision_details
            && self.review_request_digest == request.scope.review_request_digest()
    }
}

enum ConsentState {
    Pending(Box<RequestBinding>),
    Cancelled,
    Rejected(ModelRequestDisclosureError),
    Consumed,
}

/// A non-cloneable, one-shot grant bound to one displayed request disclosure.
pub struct ConsentCapability {
    state: ConsentState,
}

impl ConsentCapability {
    pub fn from_decision(disclosure: &ModelRequestDisclosure, decision: ConsentDecision) -> Self {
        let state = if let Some(error) = disclosure.rejection_error() {
            ConsentState::Rejected(error)
        } else {
            match decision {
                ConsentDecision::Approve => ConsentState::Pending(Box::new(disclosure.binding())),
                ConsentDecision::Cancel => ConsentState::Cancelled,
            }
        };
        Self { state }
    }

    /// Authorize exactly one request. Any attempt consumes the capability.
    pub fn authorize(
        &mut self,
        request: &ModelRequestDisclosure,
    ) -> Result<RequestAuthorization, ConsentError> {
        match std::mem::replace(&mut self.state, ConsentState::Consumed) {
            ConsentState::Pending(binding) if binding.matches(request) => {
                Ok(RequestAuthorization { binding: *binding })
            }
            ConsentState::Pending(_) => Err(ConsentError::Mismatch),
            ConsentState::Cancelled => Err(ConsentError::Cancelled),
            ConsentState::Rejected(error) => Err(ConsentError::Rejected(error)),
            ConsentState::Consumed => Err(ConsentError::Consumed),
        }
    }
}

impl fmt::Debug for ConsentCapability {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self.state {
            ConsentState::Pending(_) => "pending",
            ConsentState::Cancelled => "cancelled",
            ConsentState::Rejected(_) => "rejected",
            ConsentState::Consumed => "consumed",
        };
        formatter
            .debug_struct("ConsentCapability")
            .field("state", &state)
            .finish_non_exhaustive()
    }
}

/// Proof that the matching disclosure was approved and consumed once.
pub struct RequestAuthorization {
    binding: RequestBinding,
}

impl RequestAuthorization {
    pub fn matches(&self, request: &ModelRequestDisclosure) -> bool {
        self.binding.matches(request)
    }
}

impl fmt::Debug for RequestAuthorization {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RequestAuthorization { .. }")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentError {
    Cancelled,
    Mismatch,
    Rejected(ModelRequestDisclosureError),
    Consumed,
}

impl fmt::Display for ConsentError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConsentError::Cancelled => formatter.write_str("model request consent was cancelled"),
            ConsentError::Mismatch => {
                formatter.write_str("model request does not match the approved disclosure")
            }
            ConsentError::Rejected(error) => error.fmt(formatter),
            ConsentError::Consumed => {
                formatter.write_str("model request consent was already consumed")
            }
        }
    }
}

impl std::error::Error for ConsentError {}
