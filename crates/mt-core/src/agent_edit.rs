//! Inline agent-assisted editing through a built-in, verified, read-only
//! local coding agent CLI.
//!
//! This module owns the whole boundary of one inline edit: the frozen
//! selection-scoped request, the built-in `pi` profile and its mandatory
//! read-only flags, execution-free image verification against the built-in
//! release manifest, the platform image binding, the sealed subprocess
//! contract (isolated scratch directory, default-deny environment, timeouts,
//! stream caps, process-tree kill), and the strict `pi v1.10.0` JSONL wire
//! reader.
//!
//! Nothing here touches a document, a UI or an application state: a caller
//! freezes a request, shows the returned [`AgentEditDisclosure`] to its own
//! consent surface, then spends one [`AgentEditConsent`] to run it.

mod error;
mod execute;
mod launch;
mod profile;
mod request;
mod scratch;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
#[cfg(test)]
mod tests;
mod trust;
mod wire;

pub use self::error::AgentEditError;
pub use self::execute::{DEFAULT_STDERR_CAP, DEFAULT_STDOUT_CAP, DEFAULT_TIMEOUT, RunLimits};
pub use self::profile::{
    AgentEditApi, AgentEditProvider, MANDATORY_FLAGS, PROFILE_NAME, PROFILE_VERSION, PROVIDER_ID,
    PiProfile,
};
pub use self::request::{
    AgentEditAction, AgentEditRequest, MAX_CONTEXT_BYTES, MAX_INSTRUCTION_BYTES,
    MAX_SELECTION_BYTES, REPLY_FRAMING, enclosing_context,
};
pub use self::trust::{
    AgentEditAuthorization, AgentEditConsent, AgentEditDisclosure, AgentEditImageIdentity,
    AgentEditRuntime, PreparedAgentEdit, TrustedImage, TrustedReleaseManifest,
};
pub use self::wire::{AgentEditReplacement, ENVELOPE_SCHEMA, decode_stream, request_envelope};
