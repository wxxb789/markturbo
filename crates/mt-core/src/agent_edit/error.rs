//! Content-free failures of an inline agent edit.
//!
//! Every variant names a decision, never the bytes it was made about: no
//! selected text, prompt text, file content, credential or scratch path may
//! reach a diagnostic, a log line or a status notice. Paths of the *verified
//! binary* are disclosed on the consent card, not in these errors.

use std::fmt;

/// Why an inline agent edit could not be prepared, authorized or completed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentEditError {
    /// The selection was a caret: an inline agent edit never runs on nothing.
    SelectionEmpty,
    /// The selection covered the whole document (or all of its non-whitespace
    /// bytes): inline agent editing is strictly selection-scoped.
    SelectionWholeDocument,
    /// The selection was outside the frozen source.
    SelectionOutsideSource,
    /// The selection did not land on UTF-8 boundaries.
    SelectionNotUtf8Boundary,
    /// The frozen selection was larger than the adapter's cap.
    SelectionTooLarge,
    /// The source was larger than the adapter's cap.
    SourceTooLarge,
    /// A custom instruction was empty.
    InstructionEmpty,
    /// A custom instruction was longer than the adapter's cap.
    InstructionTooLong,
    /// The provider, model or base URL could not be used for an adapter run.
    ProviderConfigInvalid,
    /// No built-in adapter candidate was found.
    ImageNotDiscoverable,
    /// The candidate path was relative, missing, not a regular file, or not
    /// executable.
    ImagePathInvalid,
    /// The candidate was a shell shim or a shell interpreter.
    ImageShellShim,
    /// The candidate lived inside the opened workspace repository.
    ImageInsideWorkspace,
    /// The candidate's image digest was not bound by the built-in manifest.
    ImageNotApproved,
    /// The platform could not prove the executed image object is the verified
    /// one, so the run was refused.
    ImageIdentityUnavailable,
    /// The candidate could not be opened for verification.
    ImageAccessDenied,
    /// The per-invocation scratch root could not be created.
    ScratchUnavailable,
    /// A runtime variable required to start the platform binary is missing.
    HostEnvironmentUnavailable,
    /// The profile's mandatory read-only flag set was missing from argv.
    MandatoryFlagMissing,
    /// argv carried a flag the profile refuses.
    ForbiddenFlag,
    /// The one-use consent had already been spent.
    ConsentAlreadyUsed,
    /// The authorization was not bound to this prepared run.
    AuthorizationMismatch,
    /// The contained child could not be spawned.
    SpawnFailed,
    /// The child could not be placed in its containment boundary.
    ContainmentFailed,
    /// The run exceeded its wall-clock budget and its process tree was killed.
    TimedOut,
    /// The request was cancelled and its process tree was killed.
    Cancelled,
    /// stdout crossed its byte cap; the tree was killed.
    StdoutTooLarge,
    /// stderr crossed its byte cap; the tree was killed.
    StderrTooLarge,
    /// The child exited with a non-zero status.
    ExitFailed,
    /// stdout was not UTF-8.
    StdoutNotUtf8,
    /// A stdout record was not a JSONL object.
    WireMalformed,
    /// The stream ended without a terminal `agent_settled` event.
    WireMissingSettled,
    /// The stream ended without an assistant `message_end` event.
    WireMissingAssistantMessage,
    /// The assistant message did not finish with `stopReason == "stop"`.
    AssistantStopped,
    /// The terminal `agent_settled` event reported an abort.
    RunAborted,
    /// The assistant's reply did not carry the structured replacement.
    ReplacementMalformed,
}

impl fmt::Display for AgentEditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::SelectionEmpty => "select text to edit; a caret selects nothing",
            Self::SelectionWholeDocument => "inline agent editing never replaces a whole document",
            Self::SelectionOutsideSource => "the selection is outside the document",
            Self::SelectionNotUtf8Boundary => "the selection does not end on a character",
            Self::SelectionTooLarge => "the selection is too large for an inline agent edit",
            Self::SourceTooLarge => "the document is too large for an inline agent edit",
            Self::InstructionEmpty => "describe the change to ask for",
            Self::InstructionTooLong => "the instruction is too long",
            Self::ProviderConfigInvalid => "the configured model cannot drive the local agent",
            Self::ImageNotDiscoverable => "no verified local coding agent was found",
            Self::ImagePathInvalid => "the local coding agent path is not a usable executable",
            Self::ImageShellShim => "shell shims and interpreters are never run",
            Self::ImageInsideWorkspace => {
                "the local coding agent must live outside the opened workspace"
            }
            Self::ImageNotApproved => "the local coding agent is not a verified release image",
            Self::ImageIdentityUnavailable => {
                "this platform cannot prove the executed image is the verified one"
            }
            Self::ImageAccessDenied => "the local coding agent could not be opened",
            Self::ScratchUnavailable => "the isolated working directory could not be created",
            Self::HostEnvironmentUnavailable => {
                "a platform runtime variable required to start the agent is missing"
            }
            Self::MandatoryFlagMissing => "a mandatory read-only flag is missing",
            Self::ForbiddenFlag => "the local coding agent argv is not the built-in profile's",
            Self::ConsentAlreadyUsed => "this consent has already been used",
            Self::AuthorizationMismatch => "the authorization does not match this request",
            Self::SpawnFailed => "the local coding agent could not be started",
            Self::ContainmentFailed => {
                "the local coding agent could not be confined, so nothing ran"
            }
            Self::TimedOut => "the local coding agent timed out",
            Self::Cancelled => "the inline agent edit was cancelled",
            Self::StdoutTooLarge => "the local coding agent wrote too much output",
            Self::StderrTooLarge => "the local coding agent wrote too much error output",
            Self::ExitFailed => "the local coding agent failed",
            Self::StdoutNotUtf8 => "the local coding agent output was not text",
            Self::WireMalformed => "the local coding agent output was malformed",
            Self::WireMissingSettled => "the local coding agent did not settle",
            Self::WireMissingAssistantMessage => "the local coding agent sent no answer",
            Self::AssistantStopped => "the local coding agent answer did not finish",
            Self::RunAborted => "the local coding agent run was aborted",
            Self::ReplacementMalformed => "the local coding agent did not follow the reply format",
        })
    }
}

impl std::error::Error for AgentEditError {}
