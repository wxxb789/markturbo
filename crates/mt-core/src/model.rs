//! Reusable model-provider and outbound-request privacy contracts.
//!
//! This module owns only non-secret configuration and request authorization.
//! Credential storage, filesystem packaging, provider transport, and Review
//! semantics remain separate boundaries.

use std::fmt;

pub const MODEL_CREDENTIAL_APPLICATION: &str = "io.github.wxxb789.markturbo";

mod agent_skill;
mod call_error;
mod consent;
mod endpoint;
mod scope;

#[cfg(feature = "model-transport")]
pub(crate) mod transport;

pub(crate) use agent_skill::normalize_relative_path;
pub use agent_skill::{
    AGENT_SKILL_MAX_FILE_BYTES, AGENT_SKILL_MAX_TOTAL_BYTES, AgentSkillContentKind, AgentSkillFile,
    AgentSkillInventory, AgentSkillInventoryError, AgentSkillOmission, AgentSkillPayloadProof,
    AgentSkillProviderAdapter, AgentSkillProviderRequest, AgentSkillRequest,
    AgentSkillRequestEntry, AgentSkillSendError, encode_length_delimited_frame,
    metadata_only_source_content,
};
pub use call_error::{ModelCallError, ModelCallFailure, ModelFailureKind};
pub use consent::{
    ConsentCapability, ConsentDecision, ConsentError, ModelRequestDisclosure,
    ModelRequestDisclosureError, RequestAuthorization, RevisionDisclosureDetails,
    RevisionRequestBinding,
};
pub use scope::{OutboundScope, OutboundScopeError, OutboundScopeKind};

/// A provider wire format, independent of the endpoint vendor or model name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Provider {
    AnthropicMessages,
    OpenAiChat,
    OpenAiResponses,
}

impl Provider {
    pub const ALL: [Provider; 3] = [
        Provider::AnthropicMessages,
        Provider::OpenAiChat,
        Provider::OpenAiResponses,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Provider::AnthropicMessages => "anthropic",
            Provider::OpenAiChat => "openai-chat",
            Provider::OpenAiResponses => "openai-responses",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.key() == key)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Provider::AnthropicMessages => "Anthropic Messages",
            Provider::OpenAiChat => "OpenAI Chat Completions",
            Provider::OpenAiResponses => "OpenAI Responses",
        }
    }

    pub const fn credential_environment_variable(self) -> &'static str {
        match self {
            Provider::AnthropicMessages => "ANTHROPIC_API_KEY",
            Provider::OpenAiChat | Provider::OpenAiResponses => "OPENAI_API_KEY",
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

/// Reusable, non-secret model configuration shared by model operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelConfig {
    provider: Provider,
    model: String,
    endpoint: EndpointIdentity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndpointScheme {
    Http,
    Https,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EndpointLocation {
    Local,
    Remote,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TransportEncryption {
    Encrypted,
    Unencrypted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProxyDisclosure {
    MayUseConfiguredProxy,
    Disabled,
}

/// User-visible transport facts derived from the validated endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransportDisclosure {
    encryption: TransportEncryption,
    proxy: ProxyDisclosure,
}

/// Canonical endpoint identity used by disclosure, routing, and credentials.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EndpointIdentity {
    application: &'static str,
    provider: Provider,
    scheme: EndpointScheme,
    host: String,
    effective_port: u16,
    api_base_path: String,
    base_url: String,
    location: EndpointLocation,
    transport: TransportDisclosure,
}

/// Whether an endpoint value is complete and safe to persist.
pub fn endpoint_input_is_safe_to_persist(raw: &str) -> bool {
    endpoint::endpoint_input_is_safe_to_persist(raw)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndpointIdentityError {
    InvalidUrl(url::ParseError),
    UnsupportedScheme,
    MissingHost,
    UserInfoNotAllowed,
    QueryNotAllowed,
    FragmentNotAllowed,
    InsecureRemoteTransport,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CredentialTarget(String);

impl CredentialTarget {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for CredentialTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("CredentialTarget")
            .field(&self.0)
            .finish()
    }
}

impl fmt::Display for CredentialTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelOperation {
    Review,
    Revision,
    Translation,
}

#[cfg(test)]
mod tests;
