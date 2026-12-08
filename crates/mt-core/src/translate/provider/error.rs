//! Content-free configuration, consent, and transport error taxonomy for
//! Translation.

use std::fmt;

use crate::credentials::CredentialError;
use crate::model::{
    ConsentError, EndpointIdentity, EndpointIdentityError, ModelCallError, ModelCallFailure,
    ModelFailureKind, Provider,
};

/// A content-free model configuration or transport diagnostic.
pub enum TranslationError {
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
    ConsentRejected {
        provider: Provider,
        endpoint: EndpointIdentity,
        reason: ConsentError,
    },
    AuthorizationMismatch {
        provider: Provider,
        endpoint: EndpointIdentity,
    },
    Call {
        provider: Provider,
        endpoint: EndpointIdentity,
        error: ModelCallError,
    },
    InvalidTranslationResponse {
        provider: Provider,
        endpoint: EndpointIdentity,
    },
}

impl fmt::Display for TranslationError {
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
            Self::ConsentRejected {
                provider,
                endpoint,
                reason,
            } => write!(
                formatter,
                "{provider} request consent for {} was rejected: {reason}",
                endpoint.normalized_identity()
            ),
            Self::AuthorizationMismatch { provider, endpoint } => write!(
                formatter,
                "{provider} request authorization does not match Translation at {}; review and approve the current disclosure.",
                endpoint.normalized_identity()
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
                        "{provider} translation request to {endpoint} was cancelled."
                    ),
                    ModelCallError::Timeout => write!(
                        formatter,
                        "{provider} translation request to {endpoint} timed out."
                    ),
                    ModelCallError::TransportUnavailable => write!(
                        formatter,
                        "{provider} transport for {endpoint} could not start; verify the local TLS and network configuration."
                    ),
                    ModelCallError::RequestFailed { hint } => write!(
                        formatter,
                        "{provider} request to {endpoint} failed: {hint}"
                    ),
                    ModelCallError::MissingResponseText => write!(
                        formatter,
                        "{provider} at {endpoint} returned no translation text; verify the model and wire format."
                    ),
                    ModelCallError::ResponseTooLarge { byte_size, limit } => write!(
                        formatter,
                        "{provider} at {endpoint} returned {byte_size} decoded translation bytes, over the {limit}-byte response limit."
                    ),
                }
            }
            Self::InvalidTranslationResponse { provider, endpoint } => write!(
                formatter,
                "{provider} at {} returned an invalid translation response; verify the model and wire format.",
                endpoint.normalized_identity()
            ),
        }
    }
}

impl ModelCallFailure for TranslationError {
    fn failure_kind(&self) -> Option<ModelFailureKind> {
        match self {
            Self::CredentialAccess { .. }
            | Self::MissingCredential { .. }
            | Self::NoAvailableCredential => Some(ModelFailureKind::Credential),
            Self::UnsupportedConfiguredProvider
            | Self::InvalidEndpoint { .. }
            | Self::InvalidTranslationResponse { .. } => Some(ModelFailureKind::Provider),
            Self::Call { error, .. } => error.failure_kind(),
            _ => None,
        }
    }
}

impl fmt::Debug for TranslationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, formatter)
    }
}

impl std::error::Error for TranslationError {}
