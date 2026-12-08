//! Canonical outbound framing, disclosure scope derivation, and Review user
//! payload construction.
//!
//! Every canonical digest and outbound payload passes through this module so
//! consent inspection, Agent Skill inventory proof, and provider serialization
//! share one exact byte representation.

use std::path::Path;

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::agent_artifacts::context::{
    ContextContent, ContextInput, ContextProfile, ResolutionStatus, SelectedContext, SelectedSource,
};
#[cfg(any(test, feature = "model-transport"))]
use crate::model::AgentSkillProviderRequest;
use crate::model::{
    AgentSkillContentKind, AgentSkillOmission, AgentSkillRequest, AgentSkillRequestEntry,
    OutboundScope,
};
use crate::review as doc_review;

use super::{
    REVIEW_MAX_FILE_BYTES, REVIEW_MAX_REQUEST_BYTES, REVIEW_MAX_SOURCE_BYTES, ReviewError,
    ReviewLanguage, ReviewRequestError,
};

/// Content-free evidence that one provider payload is bound to a frozen
/// document-domain request. For an Agent Skill package, `canonical_bytes` are
/// the exact length-delimited source frames defined by `mt-core`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentReviewRequestInspection {
    source_byte_size: u64,
    canonical_byte_size: u64,
    canonical_sha256: String,
}

impl DocumentReviewRequestInspection {
    pub const fn source_byte_size(&self) -> u64 {
        self.source_byte_size
    }

    pub const fn canonical_byte_size(&self) -> u64 {
        self.canonical_byte_size
    }

    pub fn canonical_sha256(&self) -> &str {
        &self.canonical_sha256
    }
}

/// Inspect the frozen source that will be represented in the provider payload
/// without exposing source content. The payload includes this same canonical
/// digest so request inspection can bind it to the transport boundary.
pub fn inspect_document_request(
    request: &doc_review::ReviewRequest,
) -> Result<DocumentReviewRequestInspection, ReviewError> {
    let source_byte_size = document_source_byte_size(request)?;
    let canonical_bytes = match request.scope {
        doc_review::ReviewScope::AgentSkillPackage => canonical_review_source(
            request,
            document_agent_skill_request(request)?.framed_payload(),
        )?,
        doc_review::ReviewScope::Document | doc_review::ReviewScope::Selection { .. } => {
            canonical_review_source(
                request,
                request
                    .outbound_bytes()
                    .map_err(|_| ReviewError::InvalidRequest {
                        reason: ReviewRequestError::InvalidFrozenFrame,
                    })?,
            )?
        }
    };
    Ok(document_request_inspection(
        source_byte_size,
        canonical_bytes,
    ))
}

pub(super) fn inspect_agent_skill_request(
    request: &doc_review::ReviewRequest,
    agent_skill_request: &AgentSkillRequest,
) -> Result<DocumentReviewRequestInspection, ReviewError> {
    Ok(document_request_inspection(
        document_source_byte_size(request)?,
        canonical_review_source(request, agent_skill_request.framed_payload())?,
    ))
}

fn document_request_inspection(
    source_byte_size: usize,
    canonical_bytes: Vec<u8>,
) -> DocumentReviewRequestInspection {
    DocumentReviewRequestInspection {
        source_byte_size: source_byte_size as u64,
        canonical_byte_size: canonical_bytes.len() as u64,
        canonical_sha256: crate::hex::sha256(&canonical_bytes),
    }
}

pub(super) fn validate_document_request(
    request: &doc_review::ReviewRequest,
) -> Result<(), ReviewError> {
    request
        .validate()
        .map_err(|_| ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        })?;
    if request.outbound_text().is_some_and(str::is_empty) {
        return Err(ReviewError::InvalidRequest {
            reason: ReviewRequestError::EmptySource,
        });
    }
    document_source_byte_size(request)?;
    Ok(())
}

pub(super) fn document_outbound_scope(
    request: &doc_review::ReviewRequest,
) -> Result<OutboundScope, ReviewError> {
    document_source_byte_size(request)?;
    if matches!(request.scope, doc_review::ReviewScope::AgentSkillPackage) {
        return Ok(
            bind_agent_skill_context(request, document_agent_skill_request(request)?)?
                .outbound_scope(),
        );
    }
    let byte_size = request.outbound_text().map_or(0, str::len) as u64;
    if let Some(context) = &request.effective_agent_context {
        let scope = OutboundScope::document_with_effective_agent_context(
            byte_size,
            context
                .sources()
                .iter()
                .map(|source| source.occurrence().path.to_string_lossy().into_owned()),
        )
        .map_err(|_| ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        })?;
        let digest: [u8; 32] = Sha256::digest(canonical_review_source(
            request,
            request
                .outbound_bytes()
                .map_err(|_| ReviewError::InvalidRequest {
                    reason: ReviewRequestError::InvalidFrozenFrame,
                })?,
        )?)
        .into();
        return Ok(scope.bind_effective_context_request(digest));
    }
    match request.scope {
        doc_review::ReviewScope::Document => Ok(OutboundScope::document(byte_size)),
        doc_review::ReviewScope::Selection { .. } => Ok(OutboundScope::selection(byte_size)),
        doc_review::ReviewScope::AgentSkillPackage => {
            Ok(document_agent_skill_request(request)?.outbound_scope())
        }
    }
}

/// Length-delimited document and deterministic selected projection. The
/// projection contains every selected occurrence's identity and content, but
/// neither unselected sources nor available Skill bodies.
pub(super) fn canonical_review_source(
    request: &doc_review::ReviewRequest,
    source: Vec<u8>,
) -> Result<Vec<u8>, ReviewError> {
    let Some(context) = &request.effective_agent_context else {
        return Ok(source);
    };
    let context = selected_context_outbound(context)
        .and_then(|context| serde_json::to_vec(&context))
        .map_err(|_| ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        })?;
    let mut framed = b"markturbo-effective-context-review-v1\0".to_vec();
    framed.extend_from_slice(&(source.len() as u64).to_be_bytes());
    framed.extend_from_slice(&source);
    framed.extend_from_slice(&(context.len() as u64).to_be_bytes());
    framed.extend_from_slice(&context);
    if let Some(package) = request.source.package() {
        let mut inventory = serde_json::json!({
            "files": package.files().iter().map(|file| serde_json::json!({
                "path": file.path,
                "byte_size": file.byte_size,
                "inclusion_reason": file.inclusion_reason,
            })).collect::<Vec<_>>(),
            "omissions": package.omissions(),
        });
        inventory.sort_all_objects();
        let inventory =
            serde_json::to_vec(&inventory).map_err(|_| ReviewError::InvalidRequest {
                reason: ReviewRequestError::InvalidFrozenFrame,
            })?;
        framed.extend_from_slice(&(inventory.len() as u64).to_be_bytes());
        framed.extend_from_slice(&inventory);
    }
    Ok(framed)
}

pub(super) fn bind_agent_skill_context(
    request: &doc_review::ReviewRequest,
    agent_skill_request: AgentSkillRequest,
) -> Result<AgentSkillRequest, ReviewError> {
    let Some(context) = &request.effective_agent_context else {
        return Ok(agent_skill_request);
    };
    let digest = Sha256::digest(canonical_review_source(
        request,
        agent_skill_request.framed_payload(),
    )?)
    .into();
    agent_skill_request
        .with_effective_agent_context(
            context
                .sources()
                .iter()
                .map(|source| source.occurrence().path.to_string_lossy().into_owned())
                .collect(),
            digest,
        )
        .map_err(|_| ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        })
}

/// The only context representation used for outbound content or its digests.
/// Local discovery freshness metadata can cover unselected candidates and
/// therefore must not cross this boundary or influence transport identity.
#[derive(Serialize)]
struct SelectedContextOutbound<'a> {
    input: &'a ContextInput,
    profile: &'a ContextProfile,
    project_root: Option<&'a Path>,
    status: ResolutionStatus,
    assumptions: &'a [String],
    sources: &'a [SelectedSource],
    contents: &'a [ContextContent],
}

pub(super) fn selected_context_outbound(
    context: &SelectedContext,
) -> Result<serde_json::Value, serde_json::Error> {
    let mut projection = serde_json::to_value(SelectedContextOutbound {
        input: context.input(),
        profile: context.profile(),
        project_root: context.project_root(),
        status: context.status(),
        assumptions: context.assumptions(),
        sources: context.sources(),
        contents: context.contents(),
    })?;
    // Cargo feature unification may enable preserve_order for app consumers.
    // Canonical bindings must keep the headless sorted-key representation.
    projection.sort_all_objects();
    Ok(projection)
}

/// Enforce the source-content limit before disclosure or provider framing.
/// Package paths and JSON encoding are protocol framing, not source bytes.
fn document_source_byte_size(request: &doc_review::ReviewRequest) -> Result<usize, ReviewError> {
    let byte_size = match (&request.scope, &request.source) {
        (doc_review::ReviewScope::Document, doc_review::ReviewSource::Document { text, .. }) => {
            text.len()
        }
        (
            doc_review::ReviewScope::Selection { range, .. },
            doc_review::ReviewSource::Document { .. },
        ) => usize::try_from(range.len()).expect("validated document ranges fit in usize"),
        (
            doc_review::ReviewScope::AgentSkillPackage,
            doc_review::ReviewSource::AgentSkillPackage { package },
        ) => usize::try_from(package.total_byte_size())
            .expect("validated package sizes fit in usize"),
        _ => {
            return Err(ReviewError::InvalidRequest {
                reason: ReviewRequestError::InvalidFrozenFrame,
            });
        }
    };
    if !matches!(request.scope, doc_review::ReviewScope::AgentSkillPackage)
        && byte_size > REVIEW_MAX_FILE_BYTES
    {
        return Err(ReviewError::InvalidRequest {
            reason: ReviewRequestError::FileTooLarge {
                byte_size: byte_size as u64,
                limit: REVIEW_MAX_FILE_BYTES,
            },
        });
    }
    let mut byte_size = byte_size;
    if let Some(context) = &request.effective_agent_context {
        for content in context.contents() {
            if content.text.len() > REVIEW_MAX_FILE_BYTES {
                return Err(ReviewError::InvalidRequest {
                    reason: ReviewRequestError::FileTooLarge {
                        byte_size: content.text.len() as u64,
                        limit: REVIEW_MAX_FILE_BYTES,
                    },
                });
            }
            byte_size =
                byte_size
                    .checked_add(content.text.len())
                    .ok_or(ReviewError::InvalidRequest {
                        reason: ReviewRequestError::SourceTooLarge {
                            byte_size: usize::MAX,
                            limit: REVIEW_MAX_SOURCE_BYTES,
                        },
                    })?;
        }
    }
    if byte_size > REVIEW_MAX_SOURCE_BYTES {
        return Err(ReviewError::InvalidRequest {
            reason: ReviewRequestError::SourceTooLarge {
                byte_size,
                limit: REVIEW_MAX_SOURCE_BYTES,
            },
        });
    }
    Ok(byte_size)
}

/// Convert the frozen document-domain package once at the model boundary.
/// `RawBinary` exists only for an explicit user selection and must therefore
/// retain its bytes here; ordinary `Binary` entries remain metadata-only.
pub(super) fn document_agent_skill_request(
    request: &doc_review::ReviewRequest,
) -> Result<AgentSkillRequest, ReviewError> {
    let doc_review::ReviewSource::AgentSkillPackage { package } = &request.source else {
        return Err(ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        });
    };
    let mut entries = Vec::with_capacity(package.files().len());
    for file in package.files() {
        let entry = match &file.payload {
            doc_review::SkillFilePayload::Utf8 { content } => {
                AgentSkillRequestEntry::from_source_bytes(
                    &file.path,
                    &file.inclusion_reason,
                    content.as_bytes().to_vec(),
                )
            }
            doc_review::SkillFilePayload::Binary { sha256 } => {
                AgentSkillRequestEntry::metadata_only(
                    &file.path,
                    &file.inclusion_reason,
                    file.byte_size,
                    parse_sha256(sha256)?,
                )
            }
            doc_review::SkillFilePayload::RawBinary { bytes, .. } => {
                AgentSkillRequestEntry::new(&file.path, &file.inclusion_reason, bytes.clone())
            }
        }
        .map_err(|_| ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        })?;
        entries.push(entry);
    }
    let omissions = package
        .omissions()
        .iter()
        .map(|omission| {
            AgentSkillOmission::new(&omission.path, &omission.reason).map_err(|_| {
                ReviewError::InvalidRequest {
                    reason: ReviewRequestError::InvalidFrozenFrame,
                }
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    AgentSkillRequest::new(entries, omissions).map_err(|_| ReviewError::InvalidRequest {
        reason: ReviewRequestError::InvalidFrozenFrame,
    })
}

/// One frame of an Agent Skill Review or Revision payload. Fields appear in
/// sorted-key order, the order the object form serialized before it was
/// typed, so the outbound bytes stay identical.
#[derive(Serialize)]
pub(super) struct SkillFrame<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    binary_metadata: Option<BinaryMetadata>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content: Option<&'a str>,
    content_bytes: u64,
    inclusion_reason: &'a str,
    path: &'a str,
    path_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw_content_bytes: Option<&'a [u8]>,
    sha256: String,
}

#[derive(Serialize)]
struct BinaryMetadata {
    byte_size: u64,
    sha256: String,
}

/// The byte range carried by selection payloads.
#[derive(Serialize)]
pub(super) struct SelectionRangePayload {
    pub(super) start_byte: u64,
    pub(super) end_byte: u64,
}

pub(super) fn skill_frame(entry: &AgentSkillRequestEntry) -> Result<SkillFrame<'_>, ReviewError> {
    let file = entry.file();
    let invalid_frame = || ReviewError::InvalidRequest {
        reason: ReviewRequestError::InvalidFrozenFrame,
    };
    let mut frame = SkillFrame {
        binary_metadata: None,
        content: None,
        content_bytes: file.byte_size(),
        inclusion_reason: file.inclusion_reason(),
        path: file.normalized_relative_path(),
        path_bytes: file.normalized_relative_path().len(),
        raw_content_bytes: None,
        sha256: file.sha256_hex(),
    };
    match entry.content_kind() {
        AgentSkillContentKind::Utf8Text => {
            let content = std::str::from_utf8(entry.payload_bytes().ok_or_else(invalid_frame)?)
                .map_err(|_| invalid_frame())?;
            frame.content = Some(content);
        }
        AgentSkillContentKind::ExplicitRaw => {
            frame.raw_content_bytes = Some(entry.payload_bytes().ok_or_else(invalid_frame)?);
        }
        AgentSkillContentKind::MetadataOnly => {
            frame.binary_metadata = Some(BinaryMetadata {
                byte_size: file.byte_size(),
                sha256: file.sha256_hex(),
            });
        }
    }
    Ok(frame)
}

#[cfg(any(test, feature = "model-transport"))]
#[derive(Serialize)]
struct AgentSkillReviewPayload<'a> {
    canonical_source_bytes: usize,
    canonical_source_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    effective_agent_context: Option<serde_json::Value>,
    frames: Vec<SkillFrame<'a>>,
    language: &'a str,
    lens: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    omissions: Option<&'a [doc_review::SkillPackageOmission]>,
    operation: &'static str,
    schema_version: &'static str,
    scope: &'static str,
    selection_context_omitted: bool,
    selection_source_range: Option<SelectionRangePayload>,
}

#[cfg(any(test, feature = "model-transport"))]
pub(super) fn build_agent_skill_user_payload(
    request: &doc_review::ReviewRequest,
    provider_request: AgentSkillProviderRequest<'_>,
    language: ReviewLanguage,
) -> Result<String, ReviewError> {
    if !matches!(request.scope, doc_review::ReviewScope::AgentSkillPackage) {
        return Err(ReviewError::InvalidRequest {
            reason: ReviewRequestError::InvalidFrozenFrame,
        });
    }
    let canonical_frames = canonical_review_source(request, provider_request.framed_payload())?;
    let frames = provider_request
        .entries()
        .iter()
        .map(skill_frame)
        .collect::<Result<Vec<_>, ReviewError>>()?;
    let effective_agent_context =
        match &request.effective_agent_context {
            Some(context) => Some(selected_context_outbound(context).map_err(|_| {
                ReviewError::InvalidRequest {
                    reason: ReviewRequestError::InvalidFrozenFrame,
                }
            })?),
            None => None,
        };
    let omissions = request.effective_agent_context.as_ref().map(|_| {
        request
            .source
            .package()
            .expect("validated Agent Skill source")
            .omissions()
    });
    serialize_review_user_payload(AgentSkillReviewPayload {
        canonical_source_bytes: canonical_frames.len(),
        canonical_source_sha256: crate::hex::sha256(&canonical_frames),
        effective_agent_context,
        frames,
        language: language.as_str(),
        lens: request.lens.label(),
        omissions,
        operation: "read_only_review",
        schema_version: doc_review::REVIEW_SCHEMA_VERSION,
        scope: "agent_skill_package",
        selection_context_omitted: false,
        selection_source_range: None,
    })
}

#[derive(Serialize)]
struct DocumentReviewFrame<'a> {
    content: &'a str,
    content_bytes: usize,
}

#[derive(Serialize)]
struct DocumentReviewPayload<'a> {
    canonical_source_bytes: u64,
    canonical_source_sha256: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    effective_agent_context: Option<serde_json::Value>,
    frames: Vec<DocumentReviewFrame<'a>>,
    language: &'a str,
    lens: &'a str,
    operation: &'static str,
    schema_version: &'static str,
    scope: &'static str,
    selection_context_omitted: bool,
    selection_source_range: Option<SelectionRangePayload>,
}

pub(super) fn build_document_user_payload(
    request: &doc_review::ReviewRequest,
    language: ReviewLanguage,
) -> Result<String, ReviewError> {
    let inspection = inspect_document_request(request)?;
    let frames = match (&request.scope, &request.source) {
        (doc_review::ReviewScope::Document, doc_review::ReviewSource::Document { text, .. }) => {
            vec![DocumentReviewFrame {
                content: text,
                content_bytes: text.len(),
            }]
        }
        (
            doc_review::ReviewScope::Selection { range, .. },
            doc_review::ReviewSource::Document { text, .. },
        ) => {
            let content = &text[range.start as usize..range.end as usize];
            vec![DocumentReviewFrame {
                content,
                content_bytes: content.len(),
            }]
        }
        (
            doc_review::ReviewScope::AgentSkillPackage,
            doc_review::ReviewSource::AgentSkillPackage { .. },
        ) => {
            return Err(ReviewError::InvalidRequest {
                reason: ReviewRequestError::InvalidFrozenFrame,
            });
        }
        _ => {
            return Err(ReviewError::InvalidRequest {
                reason: ReviewRequestError::InvalidFrozenFrame,
            });
        }
    };
    let (scope, effective_agent_context) = match &request.effective_agent_context {
        Some(context) => (
            "document_with_effective_agent_context",
            Some(
                selected_context_outbound(context).map_err(|_| ReviewError::InvalidRequest {
                    reason: ReviewRequestError::InvalidFrozenFrame,
                })?,
            ),
        ),
        None => (scope_label(request), None),
    };
    serialize_review_user_payload(DocumentReviewPayload {
        canonical_source_bytes: inspection.canonical_byte_size(),
        canonical_source_sha256: inspection.canonical_sha256(),
        effective_agent_context,
        frames,
        language: language.as_str(),
        lens: request.lens.label(),
        operation: "read_only_review",
        schema_version: doc_review::REVIEW_SCHEMA_VERSION,
        scope,
        selection_context_omitted: request.scope.missing_context(),
        selection_source_range: match request.scope {
            doc_review::ReviewScope::Selection { range, .. } => Some(SelectionRangePayload {
                start_byte: range.start,
                end_byte: range.end,
            }),
            doc_review::ReviewScope::Document | doc_review::ReviewScope::AgentSkillPackage => None,
        },
    })
}

fn scope_label(request: &doc_review::ReviewRequest) -> &'static str {
    match request.scope {
        doc_review::ReviewScope::Document => "document",
        doc_review::ReviewScope::Selection { .. } => "selection",
        doc_review::ReviewScope::AgentSkillPackage => "agent_skill_package",
    }
}

pub(super) fn serialize_review_user_payload(
    payload: impl Serialize,
) -> Result<String, ReviewError> {
    let mut payload = serde_json::to_value(payload).map_err(|_| ReviewError::InvalidRequest {
        reason: ReviewRequestError::SourceTooLarge {
            byte_size: REVIEW_MAX_REQUEST_BYTES,
            limit: REVIEW_MAX_REQUEST_BYTES,
        },
    })?;
    payload.sort_all_objects();
    let bytes = serde_json::to_vec(&payload).map_err(|_| ReviewError::InvalidRequest {
        reason: ReviewRequestError::SourceTooLarge {
            byte_size: REVIEW_MAX_REQUEST_BYTES,
            limit: REVIEW_MAX_REQUEST_BYTES,
        },
    })?;
    if bytes.len() > REVIEW_MAX_REQUEST_BYTES {
        return Err(ReviewError::RequestTooLarge {
            byte_size: bytes.len(),
            limit: REVIEW_MAX_REQUEST_BYTES,
        });
    }
    String::from_utf8(bytes).map_err(|_| ReviewError::InvalidRequest {
        reason: ReviewRequestError::BinaryDocumentSource,
    })
}

fn parse_sha256(value: &str) -> Result<[u8; 32], ReviewError> {
    crate::hex::decode::<32>(value).ok_or(ReviewError::InvalidRequest {
        reason: ReviewRequestError::InvalidDigest,
    })
}
