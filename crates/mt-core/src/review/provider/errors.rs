//! Error taxonomies and provider-reported metadata for Review and Revision.

use std::fmt;

use crate::credentials::CredentialError;
use crate::model::{
    ConsentError, EndpointIdentity, EndpointIdentityError, ModelCallError, ModelCallFailure,
    ModelFailureKind, Provider,
};
use crate::review as doc_review;
use serde::ser::SerializeStruct;
use serde::{Deserialize, Serialize};

use super::REVIEW_PROMPT_VERSION;

/// Content-free preparation or transport diagnostic.
pub enum ReviewError {
    UnsupportedConfiguredProvider,
    InvalidEndpoint {
        provider: Provider,
        reason: EndpointIdentityError,
    },
    CredentialAccess {
        provider: Provider,
        endpoint: EndpointIdentity,
        reason: CredentialError,
    },
    MissingCredential {
        provider: Provider,
        endpoint: EndpointIdentity,
        environment_allowed: bool,
    },
    NoAvailableCredential,
    EffectiveAgentContextNotSupported {
        provider: Provider,
        endpoint: EndpointIdentity,
    },
    ConsentRejected {
        provider: Provider,
        endpoint: EndpointIdentity,
        reason: ConsentError,
    },
    AuthorizationMismatch {
        provider: Provider,
        endpoint: EndpointIdentity,
    },
    InvalidRequest {
        reason: ReviewRequestError,
    },
    RequestTooLarge {
        byte_size: usize,
        limit: usize,
    },
    Call {
        provider: Provider,
        endpoint: EndpointIdentity,
        error: ModelCallError,
    },
    MalformedResponse {
        provider: Provider,
        endpoint: EndpointIdentity,
        reason: ReviewDecodeError,
    },
}

impl ReviewError {
    /// Stable, content-free diagnostic category for owner-local evidence.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedConfiguredProvider => "unsupported_configured_provider",
            Self::InvalidEndpoint { .. } => "invalid_endpoint",
            Self::CredentialAccess { .. } => "credential_access",
            Self::MissingCredential { .. } => "missing_credential",
            Self::NoAvailableCredential => "no_available_credential",
            Self::EffectiveAgentContextNotSupported { .. } => {
                "effective_agent_context_not_supported"
            }
            Self::ConsentRejected { .. } => "consent_rejected",
            Self::AuthorizationMismatch { .. } => "authorization_mismatch",
            Self::InvalidRequest { .. } => "invalid_request",
            Self::RequestTooLarge { .. } => "request_too_large",
            Self::Call { error, .. } => error.code(),
            Self::MalformedResponse { .. } => "malformed_response",
        }
    }
}

impl ModelCallFailure for ReviewError {
    fn failure_kind(&self) -> Option<ModelFailureKind> {
        match self {
            Self::CredentialAccess { .. }
            | Self::MissingCredential { .. }
            | Self::NoAvailableCredential => Some(ModelFailureKind::Credential),
            Self::UnsupportedConfiguredProvider
            | Self::InvalidEndpoint { .. }
            | Self::MalformedResponse { .. } => Some(ModelFailureKind::Provider),
            Self::Call { error, .. } => error.failure_kind(),
            _ => None,
        }
    }
}

impl fmt::Display for ReviewError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedConfiguredProvider => formatter.write_str(
                "The configured model provider is unsupported; choose a supported wire format.",
            ),
            Self::InvalidEndpoint { provider, reason } => {
                write!(
                    formatter,
                    "{provider} endpoint configuration is invalid: {reason}"
                )
            }
            Self::CredentialAccess {
                provider,
                endpoint,
                reason,
            } => write!(
                formatter,
                "{provider} credential for {} could not be resolved: {reason}",
                endpoint.normalized_identity()
            ),
            Self::MissingCredential {
                provider,
                endpoint,
                environment_allowed,
            } => {
                write!(
                    formatter,
                    "No credential is available for {provider} at {}. Add a session or persistent credential",
                    endpoint.normalized_identity()
                )?;
                if *environment_allowed {
                    write!(
                        formatter,
                        ", or set {}.",
                        provider.credential_environment_variable()
                    )
                } else {
                    write!(
                        formatter,
                        "; an ambient {} value requires authorization for this exact endpoint.",
                        provider.credential_environment_variable()
                    )
                }
            }
            Self::NoAvailableCredential => formatter.write_str(
                "No credential is available for any supported model provider. Configure a provider and add a session or persistent credential.",
            ),
            Self::EffectiveAgentContextNotSupported { provider, endpoint } => write!(
                formatter,
                "{provider} Review at {} requires a frozen selected-context request binding.",
                endpoint.normalized_identity()
            ),
            Self::ConsentRejected {
                provider,
                endpoint,
                reason,
            } => write!(
                formatter,
                "{provider} Review request consent for {} was rejected: {reason}",
                endpoint.normalized_identity()
            ),
            Self::AuthorizationMismatch { provider, endpoint } => write!(
                formatter,
                "{provider} Review authorization does not match the current disclosure at {}; review and approve the current scope.",
                endpoint.normalized_identity()
            ),
            Self::InvalidRequest { reason } => {
                write!(formatter, "Review request is invalid: {reason}")
            }
            Self::RequestTooLarge { byte_size, limit } => write!(
                formatter,
                "Review request is {byte_size} bytes, over the {limit}-byte request limit; narrow the source scope.",
            ),
            Self::Call {
                provider,
                endpoint,
                error,
            } => {
                let endpoint = endpoint.normalized_identity();
                match error {
                    ModelCallError::Cancelled => write!(
                        formatter,
                        "{provider} Review request to {endpoint} was cancelled."
                    ),
                    ModelCallError::Timeout => write!(
                        formatter,
                        "{provider} Review request to {endpoint} timed out."
                    ),
                    ModelCallError::TransportUnavailable => write!(
                        formatter,
                        "{provider} Review transport for {endpoint} could not start; verify the local TLS and network configuration."
                    ),
                    ModelCallError::RequestFailed { hint } => write!(
                        formatter,
                        "{provider} Review request to {endpoint} failed: {hint}"
                    ),
                    ModelCallError::MissingResponseText => write!(
                        formatter,
                        "{provider} at {endpoint} returned no Review text; verify the model and wire format."
                    ),
                    ModelCallError::ResponseTooLarge { byte_size, limit } => write!(
                        formatter,
                        "{provider} at {endpoint} returned {byte_size} decoded Review bytes, over the {limit}-byte response limit."
                    ),
                }
            }
            Self::MalformedResponse {
                provider,
                endpoint,
                reason,
            } => write!(
                formatter,
                "{provider} at {} returned a malformed Review response: {reason}.",
                endpoint.normalized_identity()
            ),
        }
    }
}

impl fmt::Debug for ReviewError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl std::error::Error for ReviewError {}

/// Validation failure for a source snapshot before transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewRequestError {
    EmptySource,
    FileTooLarge {
        byte_size: u64,
        limit: usize,
    },
    SourceTooLarge {
        byte_size: usize,
        limit: usize,
    },
    InvalidDigest,
    /// The frozen request frame does not satisfy the Review contract.
    InvalidFrozenFrame,
    BinaryDocumentSource,
}

impl fmt::Display for ReviewRequestError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySource => formatter.write_str("Review source cannot be empty"),
            Self::FileTooLarge { byte_size, limit } => {
                write!(
                    formatter,
                    "Review source file is {byte_size} bytes, over the {limit}-byte limit"
                )
            }
            Self::SourceTooLarge { byte_size, limit } => {
                write!(
                    formatter,
                    "Review source is {byte_size} bytes, over the {limit}-byte aggregate limit"
                )
            }
            Self::InvalidDigest => {
                formatter.write_str("Review binary metadata requires a SHA-256 digest")
            }
            Self::InvalidFrozenFrame => {
                formatter.write_str("The frozen Review request frame is invalid")
            }
            Self::BinaryDocumentSource => {
                formatter.write_str("document and selection Review sources must be UTF-8 text")
            }
        }
    }
}

impl std::error::Error for ReviewRequestError {}

/// Strict structured-output decoding failures. Raw provider text is never
/// retained in this diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewDecodeError {
    InvalidJson,
    InvalidShape,
    InvalidAnchor,
}

impl ReviewDecodeError {
    /// One content-free classification of a domain decode failure.
    #[cfg(any(test, feature = "model-transport"))]
    pub(super) fn from_domain(error: doc_review::ReviewDecodeError) -> Self {
        match error {
            doc_review::ReviewDecodeError::Serde(category) => match category {
                serde_json::error::Category::Syntax | serde_json::error::Category::Eof => {
                    Self::InvalidJson
                }
                serde_json::error::Category::Data | serde_json::error::Category::Io => {
                    Self::InvalidShape
                }
            },
            doc_review::ReviewDecodeError::Validation(error) => Self::from_validation(error),
        }
    }

    /// Anchor resolution failures keep their own class; every other schema or
    /// limit failure is a shape failure.
    #[cfg(any(test, feature = "model-transport"))]
    pub(super) fn from_validation(error: doc_review::ReviewValidationError) -> Self {
        use doc_review::ReviewValidationError as Validation;
        match error {
            Validation::AnchorOutsideSelection
            | Validation::AnchorOutsideSource
            | Validation::AnchorQuoteAbsent
            | Validation::AnchorQuoteAmbiguous
            | Validation::SourceFindingRequiresQuote
            | Validation::AnchorPathNotInPackage(_)
            | Validation::AnchorPathNotNormalized => Self::InvalidAnchor,
            _ => Self::InvalidShape,
        }
    }
}

impl fmt::Display for ReviewDecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidJson => "response was not one complete JSON value",
            Self::InvalidShape => "response did not match the Review schema or limits",
            Self::InvalidAnchor => "response contained an invalid source anchor",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for ReviewDecodeError {}

/// Sampling settings recorded with one Review result. The initial contract
/// deliberately leaves sampling controls at provider defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSampling {
    ProviderDefaults,
}

/// Non-secret model metadata retained with the validated Review output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewMetadata {
    provider: Provider,
    requested_model: String,
    response_model: String,
    prompt_version: String,
    reasoning_effort: String,
    sampling: ReviewSampling,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewMetadataError {
    InvalidReportedModelIdentifier,
}

impl fmt::Display for ReviewMetadataError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .write_str("Review model identifier is empty, unsafe, or contains a control character")
    }
}

impl std::error::Error for ReviewMetadataError {}

impl Serialize for ReviewMetadata {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_struct("ReviewMetadata", 6)?;
        state.serialize_field("provider", self.provider.key())?;
        state.serialize_field("requested_model", &self.requested_model)?;
        state.serialize_field("response_model", &self.response_model)?;
        state.serialize_field("prompt_version", &self.prompt_version)?;
        state.serialize_field("reasoning_effort", &self.reasoning_effort)?;
        state.serialize_field("sampling", &self.sampling)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for ReviewMetadata {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wire {
            provider: String,
            requested_model: String,
            response_model: String,
            prompt_version: String,
            reasoning_effort: String,
            sampling: ReviewSampling,
        }
        let wire = Wire::deserialize(deserializer)?;
        let provider = Provider::from_key(&wire.provider)
            .ok_or_else(|| serde::de::Error::custom("unsupported Review provider"))?;
        let metadata = Self {
            provider,
            requested_model: wire.requested_model,
            response_model: wire.response_model,
            prompt_version: wire.prompt_version,
            reasoning_effort: wire.reasoning_effort,
            sampling: wire.sampling,
        };
        metadata
            .validate_model_identifiers()
            .map_err(serde::de::Error::custom)?;
        Ok(metadata)
    }
}

impl ReviewMetadata {
    pub(super) fn new(
        provider: Provider,
        requested_model: String,
        response_model: String,
    ) -> Result<Self, ReviewMetadataError> {
        let metadata = Self {
            provider,
            requested_model,
            response_model,
            prompt_version: REVIEW_PROMPT_VERSION.to_owned(),
            reasoning_effort: "medium".to_owned(),
            sampling: ReviewSampling::ProviderDefaults,
        };
        metadata.validate_model_identifiers()?;
        Ok(metadata)
    }

    #[cfg(any(test, feature = "model-transport", feature = "test-support"))]
    pub(super) fn with_prompt_version(mut self, prompt_version: &str) -> Self {
        self.prompt_version = prompt_version.to_owned();
        self
    }

    /// Construct metadata for a deterministic provider fixture or another
    /// adapter that already has a provider-reported model identifier.
    pub fn from_response(
        provider: Provider,
        requested_model: impl Into<String>,
        response_model: impl Into<String>,
    ) -> Result<Self, ReviewMetadataError> {
        Self::new(provider, requested_model.into(), response_model.into())
    }

    fn validate_model_identifiers(&self) -> Result<(), ReviewMetadataError> {
        if !is_safe_model_identifier(&self.requested_model)
            || !is_safe_model_identifier(&self.response_model)
        {
            return Err(ReviewMetadataError::InvalidReportedModelIdentifier);
        }
        Ok(())
    }

    pub const fn provider(&self) -> Provider {
        self.provider
    }

    pub fn requested_model(&self) -> &str {
        &self.requested_model
    }

    pub fn response_model(&self) -> &str {
        &self.response_model
    }

    pub fn prompt_version(&self) -> &str {
        &self.prompt_version
    }

    pub fn reasoning_effort(&self) -> &str {
        &self.reasoning_effort
    }

    pub const fn sampling(&self) -> ReviewSampling {
        self.sampling
    }
}

fn is_safe_model_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    (1..=128).contains(&bytes.len())
        && bytes[0].is_ascii_alphanumeric()
        && bytes.iter().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b':' | b'/')
        })
        && !value.ends_with('/')
        && !value.contains("//")
        && !value.contains("..")
        && !value.contains(":/")
        && ![
            "sk-",
            "sk_",
            "gsk_",
            "xai-",
            "hf_",
            "ghp_",
            "github_pat_",
            "glpat-",
            "glpat_",
            "bearer-",
            "bearer_",
        ]
        .iter()
        .any(|prefix| value.to_ascii_lowercase().starts_with(prefix))
        && !value.starts_with("AIza")
        && !value.starts_with("AKIA")
}

/// Domain Review result plus provider metadata retained with the provider result.
///
/// The domain result remains the only renderable value. Metadata is kept
/// beside it for evaluation and diagnostics and contains no source or secret.
#[derive(Clone, PartialEq, Eq)]
pub struct ReviewTransportResult {
    pub result: doc_review::ReviewResult,
    pub metadata: ReviewMetadata,
}

impl fmt::Debug for ReviewTransportResult {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReviewTransportResult")
            .field("metadata", &self.metadata)
            .field("result", &"<redacted>")
            .finish()
    }
}

/// Content-free failure categories for the independent Goal 07 provider flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionError {
    InvalidRequest,
    UnsupportedScope,
    InvalidAnswers,
    AuthorizationMismatch,
    ConsentCancelled,
    ConsentRejected,
    ConsentConsumed,
    ConsentMismatch,
    Call(ModelCallError),
    RequestTooLarge,
    MalformedResponse,
    ProposalRejected,
}

impl RevisionError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::UnsupportedScope => "unsupported_scope",
            Self::InvalidAnswers => "invalid_answers",
            Self::AuthorizationMismatch => "authorization_mismatch",
            Self::ConsentCancelled => "consent_cancelled",
            Self::ConsentRejected => "consent_rejected",
            Self::ConsentConsumed => "consent_consumed",
            Self::ConsentMismatch => "consent_mismatch",
            Self::Call(error) => error.code(),
            Self::RequestTooLarge => "request_too_large",
            Self::MalformedResponse => "malformed_response",
            Self::ProposalRejected => "proposal_rejected",
        }
    }
}

impl ModelCallFailure for RevisionError {
    fn failure_kind(&self) -> Option<ModelFailureKind> {
        match self {
            Self::MalformedResponse => Some(ModelFailureKind::Provider),
            Self::Call(error) => error.failure_kind(),
            _ => None,
        }
    }
}

impl fmt::Display for RevisionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::InvalidRequest => "Revision request is invalid",
            Self::UnsupportedScope => "Revision scope is not supported",
            Self::InvalidAnswers => "Revision answers are incomplete or invalid",
            Self::AuthorizationMismatch => {
                "Revision authorization does not match the current disclosure"
            }
            Self::ConsentCancelled => "Revision consent was cancelled",
            Self::ConsentRejected => "Revision consent was rejected",
            Self::ConsentConsumed => "Revision consent was already consumed",
            Self::ConsentMismatch => "Revision consent does not match the current disclosure",
            Self::Call(error) => match error {
                ModelCallError::Cancelled => "Revision request was cancelled",
                ModelCallError::Timeout => "Revision request timed out",
                ModelCallError::TransportUnavailable => "Revision transport could not start",
                ModelCallError::RequestFailed { hint } => {
                    return write!(formatter, "Revision provider request failed; {hint}");
                }
                ModelCallError::MissingResponseText => {
                    "Revision provider returned no response text"
                }
                ModelCallError::ResponseTooLarge { .. } => {
                    "Revision provider response exceeded its bound"
                }
            },
            Self::RequestTooLarge => "Revision request exceeded its bound",
            Self::MalformedResponse => "Revision provider response did not match revision-v1",
            Self::ProposalRejected => "Revision proposal was rejected by local validation",
        };
        formatter.write_str(message)
    }
}

impl std::error::Error for RevisionError {}
