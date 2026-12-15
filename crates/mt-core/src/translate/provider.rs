//! Translation provider preparation and transport.
//!
//! [`PreparedTranslation`] resolves non-secret model configuration and one
//! credential before the caller asks for outbound consent. The caller can then
//! disclose the exact endpoint and execute that frozen request only after consent.

mod error;
#[cfg(feature = "model-transport")]
mod transport;

#[cfg(all(test, feature = "model-transport"))]
mod tests;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use crate::credentials::{CredentialSource, CredentialVault, ResolvedCredential};
#[cfg(feature = "model-transport")]
use crate::model::transport::PreparedModel;
use crate::model::{
    ConsentCapability, EndpointIdentity, ModelCallError, ModelConfig, ModelOperation,
    ModelRequestDisclosure, OutboundScope, Provider, RequestAuthorization,
};
use crate::settings::SettingsData;
use crate::translate::cache::CacheIdentity;
use crate::translate::{
    TRANSLATION_REQUEST_TIMEOUT, Translation, TranslationRequest, TranslationScopeKind,
    TranslationService,
};

pub use self::error::TranslationError;
#[cfg(feature = "model-transport")]
use self::transport::GenAiTranslator;

/// Maximum decoded provider text retained for one Translation response.
pub const TRANSLATION_MAX_DECODED_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

/// Model configuration and credential fixed for one pending translation.
///
/// Construct this before showing consent. Its endpoint is the identity the UI
/// discloses; [`PreparedTranslation::into_service`] neither rereads settings nor
/// resolves another credential after the user approves the operation.
pub struct PreparedTranslation {
    config: ModelConfig,
    credential: ResolvedCredential,
}

/// The non-secret half of a Translation binding: provider, endpoint and model.
///
/// A local cache lookup needs this identity and nothing from the credential
/// store, so a fully cached bilingual pass resolves no credential at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslationIdentity {
    config: ModelConfig,
    environment_allowed: bool,
}

/// One immutable Translation payload coupled to the disclosure shown for it.
pub struct PreparedTranslationRequest {
    prepared: PreparedTranslation,
    request: TranslationRequest,
    disclosure: ModelRequestDisclosure,
}

impl PreparedTranslation {
    /// Resolve the provider, model, endpoint, and credential from current state.
    pub fn from_settings(
        settings: &SettingsData,
        vault: &CredentialVault,
    ) -> Result<Self, TranslationError> {
        Self::from_settings_using_environment(settings, vault, |name| std::env::var(name).ok())
    }

    #[cfg(all(test, feature = "model-transport"))]
    fn from_settings_with_environment(
        settings: &SettingsData,
        vault: &CredentialVault,
        value: Option<String>,
    ) -> Result<Self, TranslationError> {
        Self::from_settings_using_environment(settings, vault, |name| match name {
            "OPENAI_API_KEY" | "ANTHROPIC_API_KEY" => value.clone(),
            _ => None,
        })
    }

    fn from_settings_using_environment(
        settings: &SettingsData,
        vault: &CredentialVault,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, TranslationError> {
        let configured = settings.model_provider.trim();
        if !configured.is_empty() {
            let identity =
                TranslationIdentity::from_settings_using_environment(settings, &mut environment)?
                    .ok_or(TranslationError::UnsupportedConfiguredProvider)?;
            return Self::from_identity_using_environment(identity, vault, environment);
        }

        for provider in Provider::ALL {
            let identity = TranslationIdentity::for_provider(settings, provider, &mut environment);
            match identity.and_then(|identity| {
                Self::from_identity_using_environment(identity, vault, &mut environment)
            }) {
                Ok(prepared) => return Ok(prepared),
                Err(TranslationError::MissingCredential { .. }) => {}
                Err(error) => return Err(error),
            }
        }
        Err(TranslationError::NoAvailableCredential)
    }

    /// Resolve the credential for an identity fixed before any cache or
    /// consent work.
    pub fn from_identity(
        identity: TranslationIdentity,
        vault: &CredentialVault,
    ) -> Result<Self, TranslationError> {
        Self::from_identity_using_environment(identity, vault, |name| std::env::var(name).ok())
    }

    fn from_identity_using_environment(
        identity: TranslationIdentity,
        vault: &CredentialVault,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, TranslationError> {
        let config = identity.config;
        let provider = config.provider();
        let endpoint = config.endpoint();
        let target = endpoint.credential_target();
        let environment_value = identity
            .environment_allowed
            .then(|| environment(provider.credential_environment_variable()))
            .flatten();
        let credential = vault
            .resolve(
                target.as_str(),
                environment_value,
                identity.environment_allowed,
            )
            .map_err(|reason| TranslationError::CredentialAccess {
                provider,
                endpoint: endpoint.clone(),
                reason,
            })?
            .ok_or_else(|| TranslationError::MissingCredential {
                provider,
                endpoint: endpoint.clone(),
                environment_allowed: identity.environment_allowed,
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

    /// Bind an outbound payload that was already segmented by the caller.
    pub fn bind_inputs(
        self,
        inputs: Vec<String>,
        scope_kind: TranslationScopeKind,
    ) -> PreparedTranslationRequest {
        self.bind_request(TranslationRequest::from_inputs(inputs, scope_kind))
    }

    pub fn bind_request(self, request: TranslationRequest) -> PreparedTranslationRequest {
        let byte_size = request.input_bytes() as u64;
        let scope = match request.scope_kind() {
            TranslationScopeKind::Selection => OutboundScope::selection(byte_size),
            TranslationScopeKind::Block => OutboundScope::block(byte_size),
            TranslationScopeKind::Document => OutboundScope::document(byte_size),
        };
        let disclosure = self.disclosure(scope);
        PreparedTranslationRequest {
            prepared: self,
            request,
            disclosure,
        }
    }

    /// The displayed scope bound to this prepared Translation endpoint.
    fn disclosure(&self, scope: OutboundScope) -> ModelRequestDisclosure {
        ModelRequestDisclosure::new(
            ModelOperation::Translation,
            self.config.endpoint().clone(),
            scope,
        )
    }

    /// Consume one consent decision for the displayed disclosure.
    fn authorize(
        &self,
        disclosure: &ModelRequestDisclosure,
        consent: &mut ConsentCapability,
    ) -> Result<RequestAuthorization, TranslationError> {
        consent
            .authorize(disclosure)
            .map_err(|reason| TranslationError::ConsentRejected {
                provider: self.config.provider(),
                endpoint: self.config.endpoint().clone(),
                reason,
            })
    }

    fn into_service(
        self,
        disclosure: &ModelRequestDisclosure,
        authorization: RequestAuthorization,
    ) -> Result<Arc<dyn TranslationService>, TranslationError> {
        if disclosure.operation() != ModelOperation::Translation
            || disclosure.endpoint() != self.config.endpoint()
            || !authorization.matches(disclosure)
        {
            return Err(TranslationError::AuthorizationMismatch {
                provider: self.config.provider(),
                endpoint: self.config.endpoint().clone(),
            });
        }

        #[cfg(not(feature = "model-transport"))]
        {
            Err(TranslationError::Call {
                provider: self.config.provider(),
                endpoint: self.config.endpoint().clone(),
                error: ModelCallError::TransportUnavailable,
            })
        }

        #[cfg(feature = "model-transport")]
        {
            Ok(Arc::new(self.into_translator()?))
        }
    }

    /// Test the selected credential with a fixed synthetic request.
    ///
    /// The successful response is discarded. No document, settings value,
    /// workspace path, or response content is persisted or returned.
    pub fn test_connection(self) -> Result<(), TranslationError> {
        #[cfg(not(feature = "model-transport"))]
        {
            Err(TranslationError::Call {
                provider: self.config.provider(),
                endpoint: self.config.endpoint().clone(),
                error: ModelCallError::TransportUnavailable,
            })
        }

        #[cfg(feature = "model-transport")]
        {
            self.into_translator()?.test_connection()
        }
    }

    #[cfg(feature = "model-transport")]
    fn into_translator(self) -> Result<GenAiTranslator, TranslationError> {
        let model = PreparedModel::new(&self.config, self.credential.secret()).map_err(|_| {
            TranslationError::Call {
                provider: self.config.provider(),
                endpoint: self.config.endpoint().clone(),
                error: ModelCallError::TransportUnavailable,
            }
        })?;
        Ok(GenAiTranslator { model })
    }
}

impl TranslationIdentity {
    /// The configured identity, or `None` when the provider is left to
    /// discovery: a cache key must never guess which endpoint a credential
    /// will select.
    pub fn from_settings(settings: &SettingsData) -> Result<Option<Self>, TranslationError> {
        Self::from_settings_using_environment(settings, |name| std::env::var(name).ok())
    }

    fn from_settings_using_environment(
        settings: &SettingsData,
        environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<Option<Self>, TranslationError> {
        let configured = settings.model_provider.trim();
        if configured.is_empty() {
            return Ok(None);
        }
        let provider = Provider::from_key(configured)
            .ok_or(TranslationError::UnsupportedConfiguredProvider)?;
        Self::for_provider(settings, provider, environment).map(Some)
    }

    fn for_provider(
        settings: &SettingsData,
        provider: Provider,
        mut environment: impl FnMut(&str) -> Option<String>,
    ) -> Result<Self, TranslationError> {
        // Endpoint validation must precede any credential lookup or socket.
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
            .map_err(|reason| TranslationError::InvalidEndpoint { provider, reason })?;
        let endpoint = config.endpoint();
        let target = endpoint.credential_target();
        let environment_allowed = endpoint.is_vendor_default()
            || settings.model_environment_key_identity == target.as_str();
        Ok(Self {
            config,
            environment_allowed,
        })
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

    /// The content address of one block's translation for this identity.
    pub fn cache_identity(&self, target_language: &str) -> CacheIdentity {
        CacheIdentity::new(&self.config, target_language)
    }
}

impl PreparedTranslationRequest {
    /// Build the transport after the caller has obtained outbound consent.
    ///
    /// Bilingual translation owns its own reassembly, so it consumes only the
    /// authorized service and never the request payload bound for consent.
    pub fn authorize_service(
        self,
        authorization: RequestAuthorization,
    ) -> Result<Arc<dyn TranslationService>, TranslationError> {
        let disclosure = self.disclosure;
        let prepared = self.prepared;
        prepared.into_service(&disclosure, authorization)
    }

    pub const fn provider(&self) -> Provider {
        self.prepared.provider()
    }

    pub fn disclosure(&self) -> &ModelRequestDisclosure {
        &self.disclosure
    }

    pub fn authorize(
        &self,
        consent: &mut ConsentCapability,
    ) -> Result<RequestAuthorization, TranslationError> {
        self.prepared.authorize(&self.disclosure, consent)
    }

    pub fn execute(
        self,
        authorization: RequestAuthorization,
        target_lang: &str,
    ) -> anyhow::Result<Translation> {
        self.execute_with(
            authorization,
            target_lang,
            &AtomicBool::new(false),
            TRANSLATION_REQUEST_TIMEOUT,
        )
    }

    /// Execute with the caller's cancellation token and per-call deadline.
    ///
    /// This is the A17 bounded path: Translation shares the same exchange
    /// contract as Review and Revision instead of relying on the client's
    /// connection timeout alone.
    pub fn execute_with(
        self,
        authorization: RequestAuthorization,
        target_lang: &str,
        cancelled: &AtomicBool,
        timeout: Duration,
    ) -> anyhow::Result<Translation> {
        let service = self
            .prepared
            .into_service(&self.disclosure, authorization)?;
        self.request
            .execute_with(target_lang, service.as_ref(), cancelled, timeout)
    }
}

impl fmt::Debug for PreparedTranslationRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedTranslationRequest")
            .field("prepared", &self.prepared)
            .field("disclosure", &self.disclosure)
            .field("payload", &"<redacted>")
            .finish()
    }
}

impl fmt::Debug for PreparedTranslation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PreparedTranslation")
            .field("config", &self.config)
            .field("credential_source", &self.credential.source())
            .finish()
    }
}

#[cfg(all(test, not(feature = "model-transport")))]
mod ablation_tests {
    use super::*;
    use crate::test_support::credentials::FakeCredentialStore;

    #[test]
    fn measurement_build_reports_the_removed_transport_after_preparation() {
        let mut settings = SettingsData::default();
        settings.model_provider = Provider::OpenAiChat.key().into();
        let endpoint = EndpointIdentity::parse(Provider::OpenAiChat, None).unwrap();
        let vault = CredentialVault::with_store(Arc::new(FakeCredentialStore::default()));
        vault
            .replace_session(
                endpoint.credential_target().to_string(),
                "placeholder".into(),
            )
            .unwrap();
        let prepared = PreparedTranslation::from_settings(&settings, &vault).unwrap();
        let disclosure = prepared.disclosure(OutboundScope::selection(0));
        let mut consent =
            ConsentCapability::from_decision(&disclosure, crate::model::ConsentDecision::Approve);
        let authorization = prepared.authorize(&disclosure, &mut consent).unwrap();

        let error = match prepared.into_service(&disclosure, authorization) {
            Ok(_) => panic!("model transport unexpectedly available"),
            Err(error) => error,
        };
        assert!(matches!(
            error,
            TranslationError::Call {
                error: ModelCallError::TransportUnavailable,
                ..
            }
        ));
    }
}
