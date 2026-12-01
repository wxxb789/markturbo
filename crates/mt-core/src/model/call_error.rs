//! The one content-free taxonomy for a failed model call.
//!
//! Review, Revision and Translation deliver their request the same way, so
//! their public errors stop redeclaring the same delivery kinds: the kinds are
//! defined here once, and each operation carries them in one `Call` variant
//! with its own operation wording.

/// The shared delivery failure kinds of a model call: the same list for
/// Review, Revision and Translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelCallError {
    Cancelled,
    Timeout,
    TransportUnavailable,
    RequestFailed { hint: &'static str },
    MissingResponseText,
    ResponseTooLarge { byte_size: usize, limit: usize },
}

/// How one model-call failure counts as local usage evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelFailureKind {
    Credential,
    Provider,
}

/// The classification every operation's model-call error exposes, so the app
/// classifies once and never per operation.
pub trait ModelCallFailure {
    fn failure_kind(&self) -> Option<ModelFailureKind>;
}

impl ModelCallError {
    /// Stable, content-free diagnostic category for owner-local evidence.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::Timeout => "timeout",
            Self::TransportUnavailable => "transport_unavailable",
            Self::RequestFailed { .. } => "request_failed",
            Self::MissingResponseText => "missing_response_text",
            Self::ResponseTooLarge { .. } => "response_too_large",
        }
    }

    /// The shared classification, or `None` for a call the user withdrew.
    pub const fn failure_kind(self) -> Option<ModelFailureKind> {
        match self {
            Self::Cancelled => None,
            Self::Timeout
            | Self::TransportUnavailable
            | Self::RequestFailed { .. }
            | Self::MissingResponseText
            | Self::ResponseTooLarge { .. } => Some(ModelFailureKind::Provider),
        }
    }
}

impl ModelCallFailure for ModelCallError {
    fn failure_kind(&self) -> Option<ModelFailureKind> {
        ModelCallError::failure_kind(*self)
    }
}
