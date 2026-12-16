//! Read-only Review and approved Revision request preparation, structured
//! transport, and decoding.
//!
//! Review deliberately shares the Goal 05A model configuration, credential,
//! endpoint, and consent boundary with Translation. The source side of this
//! module is a frozen snapshot: transport never rereads a document, settings,
//! workspace, or Effective Agent Context after preparation.

mod errors;
mod execute;
mod framing;
mod revision;
#[cfg(feature = "model-transport")]
mod schema;
#[cfg(test)]
mod test_helpers;
#[cfg(test)]
mod tests;

use std::fmt;
use std::time::Duration;

use crate::credentials::{CredentialSource, CredentialVault, ResolvedCredential};
use crate::model::{
    ConsentCapability, EndpointIdentity, ModelConfig, ModelOperation, ModelRequestDisclosure,
    OutboundScope, Provider, RequestAuthorization,
};
#[cfg(feature = "model-transport")]
use crate::model::{ModelCallError, transport::PreparedModel};
use crate::review as doc_review;
use crate::settings::SettingsData;
use serde::{Deserialize, Serialize};

pub use self::errors::{
    ReviewDecodeError, ReviewError, ReviewMetadata, ReviewMetadataError, ReviewRequestError,
    ReviewSampling, ReviewTransportResult, RevisionError,
};
pub use self::execute::{
    PreparedDocumentReviewRequest, ReviewExecutionError, ReviewExecutionRecord,
};
pub use self::framing::{DocumentReviewRequestInspection, inspect_document_request};
pub use self::revision::{
    PreparedRevisionRequest, RevisionAnswer, RevisionAnswerError, RevisionAnswers,
    RevisionExecutionError, RevisionExecutionRecord, RevisionQuestionCoverage,
    RevisionQuestionCoverageStatus, RevisionTransportResult, ValidatedRevisionCapture,
    decode_revision_capture, revision_question_id, revision_request_binding,
};

/// The fixed Review system prompt version recorded in every successful result.
pub const REVIEW_PROMPT_VERSION: &str = "review-v1";

/// Maximum bytes in one text or binary package file.
///
/// Alias of [`crate::model::AGENT_SKILL_MAX_FILE_BYTES`], the single owner.
pub const REVIEW_MAX_FILE_BYTES: usize = crate::model::AGENT_SKILL_MAX_FILE_BYTES;

/// Maximum source bytes disclosed by one Review request.
///
/// Alias of [`crate::model::AGENT_SKILL_MAX_TOTAL_BYTES`], the single owner.
pub const REVIEW_MAX_SOURCE_BYTES: usize = crate::model::AGENT_SKILL_MAX_TOTAL_BYTES;

/// Maximum serialized user payload sent to a provider.
pub const REVIEW_MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;

/// Maximum provider-generated tokens requested for one Review response.
pub const REVIEW_MAX_OUTPUT_TOKENS: u32 = 8_192;

/// Maximum decoded response text retained from a provider.
pub const REVIEW_MAX_DECODED_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// Default upper bound for one provider request.
pub const REVIEW_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// The independent structured-output contract for Goal 07 Revision.
pub const REVISION_SCHEMA_VERSION: &str = "revision-v1";

/// The fixed system prompt version recorded with one Revision result.
pub const REVISION_PROMPT_VERSION: &str = REVISION_SCHEMA_VERSION;

/// Maximum bytes in one user-authored revision answer.
pub const REVISION_MAX_ANSWER_BYTES: usize = 16 * 1024;

/// Maximum serialized Revision request payload.
pub const REVISION_MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;

/// Maximum decoded Revision response retained from a provider.
pub const REVISION_MAX_DECODED_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// Maximum provider-generated tokens requested for one Revision response.
pub const REVISION_MAX_OUTPUT_TOKENS: u32 = REVIEW_MAX_OUTPUT_TOKENS;

/// Default upper bound for one Revision provider request.
pub const REVISION_REQUEST_TIMEOUT: Duration = REVIEW_REQUEST_TIMEOUT;

/// Interface language for generated Review prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewLanguage {
    English,
    SimplifiedChinese,
}

impl ReviewLanguage {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::English => "en-US",
            Self::SimplifiedChinese => "zh-CN",
        }
    }
}

/// Decode either the provider Review wire object or the serialized output of
/// an already validated Review capture. The latter form is useful to
/// owner-local tools because `ReviewModelOutput` intentionally does not expose
/// an unrestricted `Deserialize` implementation.
pub fn decode_review_output_capture(
    input: &str,
    request: &doc_review::ReviewRequest,
) -> Result<doc_review::ReviewModelOutput, doc_review::ReviewDecodeError> {
    match doc_review::ReviewModelOutput::decode_json(input, request) {
        Ok(output) => Ok(output),
        Err(wire_error) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct ValidatedReviewOutputWire {
                schema_version: String,
                scope: doc_review::ReviewScope,
                understood_intent: doc_review::ReviewSections,
                findings: Vec<doc_review::Finding>,
                clarification_questions: Vec<doc_review::ClarificationQuestion>,
            }

            let decoded =
                serde_json::from_str::<ValidatedReviewOutputWire>(input).map_err(|_| wire_error)?;
            let output = doc_review::ReviewModelOutput {
                schema_version: decoded.schema_version,
                scope: decoded.scope,
                understood_intent: decoded.understood_intent,
                findings: decoded.findings,
                clarification_questions: decoded.clarification_questions,
            };
            output
                .validate_against(request)
                .map_err(doc_review::ReviewDecodeError::Validation)?;
            Ok(output)
        }
    }
}

/// Model and credential configuration fixed before consent is shown.
pub struct PreparedReview {
    config: ModelConfig,
    credential: ResolvedCredential,
}

impl PreparedReview {
    /// Resolve provider, model, endpoint, and credential from current state.
    pub fn from_settings(
        settings: &SettingsData,
        vault: &CredentialVault,
    ) -> Result<Self, ReviewError> {
        Self::from_settings_using_environment(settings, vault, |name| std::env::var(name).ok())
    }

    fn from_settings_using_environment(
        settings: &SettingsData,
        vault: &CredentialVault,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, ReviewError> {
        let configured = settings.model_provider.trim();
        if !configured.is_empty() {
            let provider =
                Provider::from_key(configured).ok_or(ReviewError::UnsupportedConfiguredProvider)?;
            return Self::for_provider(settings, vault, provider, &mut environment);
        }

        for provider in Provider::ALL {
            match Self::for_provider(settings, vault, provider, &mut environment) {
                Ok(prepared) => return Ok(prepared),
                Err(ReviewError::MissingCredential { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Err(ReviewError::NoAvailableCredential)
    }

    fn for_provider(
        settings: &SettingsData,
        vault: &CredentialVault,
        provider: Provider,
        environment: &mut impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, ReviewError> {
        let configured_model = settings.model_name.trim();
        let model = if configured_model.is_empty() {
            environment("MARKTURBO_MODEL")
                .filter(|value| !value.trim().is_empty())
                .or_else(|| {
                    environment("MARKTURBO_TRANSLATE_MODEL")
                        .filter(|value| !value.trim().is_empty())
                })
        } else {
            Some(configured_model.to_owned())
        };
        let config = ModelConfig::new(provider, model.as_deref(), Some(&settings.model_base_url))
            .map_err(|reason| ReviewError::InvalidEndpoint { provider, reason })?;
        let endpoint = config.endpoint();
        let target = endpoint.credential_target();
        let environment_allowed = endpoint.is_vendor_default()
            || settings.model_environment_key_identity == target.as_str();
        let environment_value = environment_allowed
            .then(|| environment(provider.credential_environment_variable()))
            .flatten();
        let credential = vault
            .resolve(target.as_str(), environment_value, environment_allowed)
            .map_err(|reason| ReviewError::CredentialAccess {
                provider,
                endpoint: endpoint.clone(),
                reason,
            })?
            .ok_or_else(|| ReviewError::MissingCredential {
                provider,
                endpoint: endpoint.clone(),
                environment_allowed,
            })?;
        Ok(Self { config, credential })
    }

    pub fn model_config(&self) -> &ModelConfig {
        &self.config
    }

    pub const fn provider(&self) -> Provider {
        self.config.provider()
    }

    pub fn endpoint(&self) -> &EndpointIdentity {
        self.config.endpoint()
    }

    pub fn credential_source(&self) -> CredentialSource {
        self.credential.source()
    }

    /// The resolved credential, for a local subprocess that receives it
    /// through its environment. Never log, display or persist it.
    pub fn credential_secret(&self) -> &str {
        self.credential.secret()
    }

    /// Create a disclosure only for an allowed scope. Named context requires
    /// the frozen document request binding before consent can be created.
    pub fn disclosure(&self, scope: OutboundScope) -> Result<ModelRequestDisclosure, ReviewError> {
        if !scope.permits_review() {
            return Err(ReviewError::EffectiveAgentContextNotSupported {
                provider: self.provider(),
                endpoint: self.endpoint().clone(),
            });
        }
        Ok(ModelRequestDisclosure::new(
            ModelOperation::Review,
            self.endpoint().clone(),
            scope,
        ))
    }

    fn authorize(
        &self,
        disclosure: &ModelRequestDisclosure,
        consent: &mut ConsentCapability,
    ) -> Result<RequestAuthorization, ReviewError> {
        if disclosure.operation() != ModelOperation::Review
            || disclosure.endpoint() != self.endpoint()
            || !disclosure.scope().permits_review()
        {
            return Err(ReviewError::AuthorizationMismatch {
                provider: self.provider(),
                endpoint: self.endpoint().clone(),
            });
        }
        consent
            .authorize(disclosure)
            .map_err(|reason| ReviewError::ConsentRejected {
                provider: self.provider(),
                endpoint: self.endpoint().clone(),
                reason,
            })
    }

    #[cfg(feature = "model-transport")]
    fn into_model(self) -> Result<PreparedModel, ReviewError> {
        PreparedModel::new(&self.config, self.credential.secret()).map_err(|_| ReviewError::Call {
            provider: self.provider(),
            endpoint: self.endpoint().clone(),
            error: ModelCallError::TransportUnavailable,
        })
    }
}

impl fmt::Debug for PreparedReview {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedReview")
            .field("config", &self.config)
            .field("credential_source", &self.credential.source())
            .finish()
    }
}
