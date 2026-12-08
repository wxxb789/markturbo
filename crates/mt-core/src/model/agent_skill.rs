use std::fmt;

use sha2::{Digest as _, Sha256};

use super::consent::{
    ModelRequestDisclosure, RequestAuthorization, RevisionDisclosureDetails, RevisionRequestBinding,
};
use super::scope::{OutboundScope, OutboundScopeError};
use super::{EndpointIdentity, ModelOperation};

/// Maximum source bytes accepted from one Agent Skill package file.
///
/// Single owner for every 512 KiB / 4 MiB source bound: the document-domain
/// package in [`crate::review`] and the Review provider envelope alias these
/// constants instead of restating them.
pub const AGENT_SKILL_MAX_FILE_BYTES: usize = 512 * 1024;
pub const AGENT_SKILL_MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;

const AGENT_SKILL_SHA256_BYTES: usize = 32;
const AGENT_SKILL_FRAME_LENGTH_BYTES: usize = std::mem::size_of::<u64>();
const METADATA_FRAME_VERSION: &[u8] = b"markturbo-agent-skill-metadata-v1\0";
const METADATA_FRAME_CONTENT_BYTES: usize =
    METADATA_FRAME_VERSION.len() + AGENT_SKILL_FRAME_LENGTH_BYTES + (AGENT_SKILL_SHA256_BYTES * 2);

/// Deterministic metadata substituted for source bytes that were not
/// explicitly selected. The frame carries the source size and SHA-256 only.
pub fn metadata_only_source_content(byte_size: u64, sha256: &str) -> Vec<u8> {
    let mut content = Vec::with_capacity(
        METADATA_FRAME_VERSION.len() + AGENT_SKILL_FRAME_LENGTH_BYTES + sha256.len(),
    );
    content.extend_from_slice(METADATA_FRAME_VERSION);
    content.extend_from_slice(&byte_size.to_be_bytes());
    content.extend_from_slice(sha256.as_bytes());
    content
}

/// How an Agent Skill file is represented at the provider boundary.
///
/// Invalid UTF-8 is metadata-only by default. A caller that explicitly chose
/// to disclose those bytes may use `ExplicitRaw`; that distinction is retained
/// in the frozen request so an adapter cannot mistake an omitted payload for an
/// empty file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentSkillContentKind {
    Utf8Text,
    MetadataOnly,
    ExplicitRaw,
}

impl AgentSkillContentKind {
    pub const fn includes_raw_content(self) -> bool {
        matches!(self, Self::Utf8Text | Self::ExplicitRaw)
    }

    pub const fn is_metadata_only(self) -> bool {
        matches!(self, Self::MetadataOnly)
    }
}

/// One file disclosed as part of an outbound Agent Skill package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillFile {
    normalized_relative_path: String,
    byte_size: u64,
    sha256: [u8; AGENT_SKILL_SHA256_BYTES],
    inclusion_reason: String,
}

impl AgentSkillFile {
    fn new_with_sha256(
        relative_path: impl AsRef<str>,
        byte_size: u64,
        sha256: [u8; AGENT_SKILL_SHA256_BYTES],
        inclusion_reason: impl Into<String>,
    ) -> Result<Self, AgentSkillInventoryError> {
        let inclusion_reason = inclusion_reason.into().trim().to_owned();
        if inclusion_reason.is_empty() {
            return Err(AgentSkillInventoryError::EmptyInclusionReason);
        }
        validate_file_size(byte_size)?;
        Ok(Self {
            normalized_relative_path: normalize_relative_path(relative_path.as_ref())?,
            byte_size,
            sha256,
            inclusion_reason,
        })
    }

    pub fn normalized_relative_path(&self) -> &str {
        &self.normalized_relative_path
    }

    /// The canonical UTF-8 bytes used for deterministic package ordering.
    pub fn normalized_relative_path_bytes(&self) -> &[u8] {
        self.normalized_relative_path.as_bytes()
    }

    pub const fn byte_size(&self) -> u64 {
        self.byte_size
    }

    /// SHA-256 of the complete source bytes, even when raw content is omitted.
    pub const fn sha256(&self) -> &[u8; AGENT_SKILL_SHA256_BYTES] {
        &self.sha256
    }

    pub fn sha256_hex(&self) -> String {
        crate::hex::encode(&self.sha256)
    }

    pub fn inclusion_reason(&self) -> &str {
        &self.inclusion_reason
    }
}

/// The exact file inventory disclosed for an Agent Skill request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillInventory {
    files: Vec<AgentSkillFile>,
    omissions: Vec<AgentSkillOmission>,
    total_byte_size: u64,
}

impl AgentSkillInventory {
    fn new(
        mut files: Vec<AgentSkillFile>,
        mut omissions: Vec<AgentSkillOmission>,
    ) -> Result<Self, AgentSkillInventoryError> {
        files.sort_by(compare_normalized_paths);
        omissions.sort_by(compare_normalized_paths);
        if files
            .windows(2)
            .any(|files| files[0].normalized_relative_path == files[1].normalized_relative_path)
            || omissions.windows(2).any(|omissions| {
                omissions[0].normalized_relative_path == omissions[1].normalized_relative_path
            })
            || files.iter().any(|file| {
                omissions
                    .binary_search_by(|omission| compare_normalized_paths(omission, file))
                    .is_ok()
            })
        {
            return Err(AgentSkillInventoryError::DuplicatePath);
        }
        let total_byte_size = files.iter().try_fold(0_u64, |total, file| {
            total
                .checked_add(file.byte_size)
                .ok_or(AgentSkillInventoryError::ByteSizeOverflow)
        })?;
        validate_total_size(total_byte_size)?;
        Ok(Self {
            files,
            omissions,
            total_byte_size,
        })
    }

    pub fn files(&self) -> &[AgentSkillFile] {
        &self.files
    }

    pub const fn total_byte_size(&self) -> u64 {
        self.total_byte_size
    }

    pub fn omissions(&self) -> &[AgentSkillOmission] {
        &self.omissions
    }

    pub const fn is_partial(&self) -> bool {
        !self.omissions.is_empty()
    }

    /// Whether the supplied immutable payload exposes exactly this inventory.
    pub fn matches_payload(&self, entries: &[AgentSkillRequestEntry]) -> bool {
        self.files.len() == entries.len()
            && self
                .files
                .iter()
                .zip(entries)
                .all(|(file, entry)| file == entry.file())
    }
}

/// One normally in-scope supporting file deliberately omitted from a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentSkillOmission {
    normalized_relative_path: String,
    reason: String,
}

impl AgentSkillOmission {
    pub fn new(
        relative_path: impl AsRef<str>,
        reason: impl Into<String>,
    ) -> Result<Self, AgentSkillInventoryError> {
        let reason = reason.into().trim().to_owned();
        if reason.is_empty() {
            return Err(AgentSkillInventoryError::EmptyOmissionReason);
        }
        Ok(Self {
            normalized_relative_path: normalize_relative_path(relative_path.as_ref())?,
            reason,
        })
    }

    pub fn normalized_relative_path(&self) -> &str {
        &self.normalized_relative_path
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// One immutable payload entry and the disclosure metadata derived from it.
pub struct AgentSkillRequestEntry {
    file: AgentSkillFile,
    bytes: Option<Box<[u8]>>,
    content_kind: AgentSkillContentKind,
}

impl AgentSkillRequestEntry {
    /// Construct an entry with explicitly selected raw content.
    ///
    /// Compatibility constructor for explicit raw disclosure; filesystem
    /// callers should use [`Self::from_source_bytes`], which omits invalid
    /// UTF-8 by default.
    pub fn new(
        relative_path: impl AsRef<str>,
        inclusion_reason: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<Self, AgentSkillInventoryError> {
        Self::from_bytes_with_kind(
            relative_path,
            inclusion_reason,
            bytes.into(),
            AgentSkillContentKind::ExplicitRaw,
        )
    }

    /// Build a package entry using Goal 06 disclosure policy: valid UTF-8 is
    /// sent, while binary/non-UTF-8 bytes become metadata-only.
    pub fn from_source_bytes(
        relative_path: impl AsRef<str>,
        inclusion_reason: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<Self, AgentSkillInventoryError> {
        let bytes = bytes.into();
        let kind = if std::str::from_utf8(&bytes).is_ok() {
            AgentSkillContentKind::Utf8Text
        } else {
            AgentSkillContentKind::MetadataOnly
        };
        Self::from_bytes_with_kind(relative_path, inclusion_reason, bytes, kind)
    }

    /// Construct metadata without retaining or disclosing the raw source.
    pub fn metadata_only(
        relative_path: impl AsRef<str>,
        inclusion_reason: impl Into<String>,
        byte_size: u64,
        sha256: [u8; AGENT_SKILL_SHA256_BYTES],
    ) -> Result<Self, AgentSkillInventoryError> {
        Ok(Self {
            file: AgentSkillFile::new_with_sha256(
                relative_path,
                byte_size,
                sha256,
                inclusion_reason,
            )?,
            bytes: None,
            content_kind: AgentSkillContentKind::MetadataOnly,
        })
    }

    fn from_bytes_with_kind(
        relative_path: impl AsRef<str>,
        inclusion_reason: impl Into<String>,
        bytes: Vec<u8>,
        content_kind: AgentSkillContentKind,
    ) -> Result<Self, AgentSkillInventoryError> {
        let byte_size =
            u64::try_from(bytes.len()).map_err(|_| AgentSkillInventoryError::ByteSizeOverflow)?;
        let sha256 = sha256_digest(&bytes);
        let file =
            AgentSkillFile::new_with_sha256(relative_path, byte_size, sha256, inclusion_reason)?;
        let bytes = if content_kind.includes_raw_content() {
            Some(bytes.into_boxed_slice())
        } else {
            None
        };
        Ok(Self {
            file,
            bytes,
            content_kind,
        })
    }

    pub fn file(&self) -> &AgentSkillFile {
        &self.file
    }

    pub const fn content_kind(&self) -> AgentSkillContentKind {
        self.content_kind
    }

    pub const fn is_metadata_only(&self) -> bool {
        self.content_kind.is_metadata_only()
    }

    pub const fn sha256(&self) -> &[u8; AGENT_SKILL_SHA256_BYTES] {
        self.file.sha256()
    }

    pub fn sha256_hex(&self) -> String {
        self.file.sha256_hex()
    }

    /// The raw content exposed to an adapter, if explicitly included.
    pub fn payload_bytes(&self) -> Option<&[u8]> {
        self.bytes.as_deref()
    }

    /// Compatibility view for the pre-Review raw payload API; metadata-only
    /// entries return an empty slice.
    pub fn bytes(&self) -> &[u8] {
        self.bytes.as_deref().unwrap_or_default()
    }

    /// Deterministic frame covering this inventory entry. Metadata-only entries
    /// contribute path, byte size, and SHA-256 without raw source bytes.
    pub fn length_delimited_frame(&self) -> Vec<u8> {
        match self.payload_bytes() {
            Some(bytes) => {
                encode_length_delimited_frame(&self.file.normalized_relative_path, bytes)
                    .expect("the entry path was normalized during construction")
            }
            None => encode_length_delimited_frame(
                &self.file.normalized_relative_path,
                &metadata_only_source_content(self.file.byte_size(), &self.file.sha256_hex()),
            )
            .expect("the entry path was normalized during construction"),
        }
    }

    fn framed_byte_len(&self) -> u64 {
        let content_len = u64::try_from(
            self.payload_bytes()
                .map_or(METADATA_FRAME_CONTENT_BYTES, <[u8]>::len),
        )
        .unwrap_or(u64::MAX);
        let header_len = u64::try_from(AGENT_SKILL_FRAME_LENGTH_BYTES * 2)
            .unwrap_or(u64::MAX)
            .saturating_add(
                u64::try_from(self.file.normalized_relative_path.len()).unwrap_or(u64::MAX),
            );
        header_len.saturating_add(content_len)
    }
}

impl fmt::Debug for AgentSkillRequestEntry {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentSkillRequestEntry")
            .field("file", &self.file)
            .field("payload", &"<redacted>")
            .finish()
    }
}

/// The only Agent Skill payload view exposed to a provider adapter.
pub struct AgentSkillProviderRequest<'a> {
    entries: &'a [AgentSkillRequestEntry],
}

impl AgentSkillProviderRequest<'_> {
    pub fn entries(&self) -> &[AgentSkillRequestEntry] {
        self.entries
    }

    pub fn framed_payload(&self) -> Vec<u8> {
        self.entries
            .iter()
            .flat_map(AgentSkillRequestEntry::length_delimited_frame)
            .collect()
    }

    pub fn raw_content_bytes(&self) -> u64 {
        self.entries
            .iter()
            .filter_map(AgentSkillRequestEntry::payload_bytes)
            .map(|bytes| u64::try_from(bytes.len()).unwrap_or(u64::MAX))
            .fold(0, u64::saturating_add)
    }
}

/// Evidence that an immutable package inventory and the provider payload have
/// the same included files, without exposing source text in diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentSkillPayloadProof {
    inventory_file_count: usize,
    payload_entry_count: usize,
    metadata_only_entry_count: usize,
    raw_content_bytes: u64,
    framed_payload_bytes: u64,
    exact: bool,
}

impl AgentSkillPayloadProof {
    pub const fn inventory_file_count(self) -> usize {
        self.inventory_file_count
    }

    pub const fn payload_entry_count(self) -> usize {
        self.payload_entry_count
    }

    pub const fn metadata_only_entry_count(self) -> usize {
        self.metadata_only_entry_count
    }

    pub const fn raw_content_bytes(self) -> u64 {
        self.raw_content_bytes
    }

    pub const fn framed_payload_bytes(self) -> u64 {
        self.framed_payload_bytes
    }

    pub const fn is_exact(self) -> bool {
        self.exact
    }
}

/// Provider boundary for an already frozen Agent Skill package.
pub trait AgentSkillProviderAdapter {
    type Error;

    fn endpoint(&self) -> &EndpointIdentity;
    fn send(&mut self, request: AgentSkillProviderRequest<'_>) -> Result<(), Self::Error>;
}

#[derive(Debug, PartialEq, Eq)]
pub enum AgentSkillSendError<E> {
    AuthorizationMismatch,
    Adapter(E),
}

/// Exact Agent Skill payload paired with its non-divergent disclosure scope.
pub struct AgentSkillRequest {
    entries: Vec<AgentSkillRequestEntry>,
    scope: OutboundScope,
}

impl AgentSkillRequest {
    pub fn new(
        mut entries: Vec<AgentSkillRequestEntry>,
        omissions: Vec<AgentSkillOmission>,
    ) -> Result<Self, AgentSkillInventoryError> {
        entries.sort_by(|left, right| compare_normalized_paths(&left.file, &right.file));
        let inventory = AgentSkillInventory::new(
            entries.iter().map(|entry| entry.file.clone()).collect(),
            omissions,
        )?;
        let request = Self {
            entries,
            scope: OutboundScope::agent_skill_package(inventory),
        };
        request.verify_inventory_payload()?;
        Ok(request)
    }

    pub fn payload_entries(&self) -> &[AgentSkillRequestEntry] {
        &self.entries
    }

    pub fn inventory(&self) -> &AgentSkillInventory {
        self.scope
            .agent_skill_inventory()
            .expect("an Agent Skill request always owns an Agent Skill scope")
    }

    pub fn outbound_scope(&self) -> OutboundScope {
        self.scope.clone()
    }

    /// Decorate the same frozen inventory scope, retaining the adapter's exact
    /// scope identity while adding the explicitly selected Review evidence.
    pub(crate) fn with_effective_agent_context(
        mut self,
        sources: Vec<String>,
        digest: [u8; 32],
    ) -> Result<Self, OutboundScopeError> {
        self.scope.attach_skill_effective_context(sources, digest)?;
        Ok(self)
    }

    pub fn framed_payload(&self) -> Vec<u8> {
        AgentSkillProviderRequest {
            entries: &self.entries,
        }
        .framed_payload()
    }

    pub fn inventory_payload_matches(&self) -> bool {
        self.inventory().matches_payload(&self.entries)
    }

    pub fn verify_inventory_payload(&self) -> Result<(), AgentSkillInventoryError> {
        if self.inventory_payload_matches() {
            Ok(())
        } else {
            Err(AgentSkillInventoryError::InventoryPayloadMismatch)
        }
    }

    pub fn payload_proof(&self) -> AgentSkillPayloadProof {
        let provider_request = AgentSkillProviderRequest {
            entries: &self.entries,
        };
        let framed_payload_bytes = self
            .entries
            .iter()
            .map(AgentSkillRequestEntry::framed_byte_len)
            .fold(0, u64::saturating_add);
        AgentSkillPayloadProof {
            inventory_file_count: self.inventory().files().len(),
            payload_entry_count: self.entries.len(),
            metadata_only_entry_count: self
                .entries
                .iter()
                .filter(|entry| entry.is_metadata_only())
                .count(),
            raw_content_bytes: provider_request.raw_content_bytes(),
            framed_payload_bytes,
            exact: self.inventory_payload_matches(),
        }
    }

    pub fn disclosure(
        &self,
        operation: ModelOperation,
        endpoint: EndpointIdentity,
    ) -> ModelRequestDisclosure {
        ModelRequestDisclosure::new(operation, endpoint, self.outbound_scope())
    }

    /// Build a complete Revision disclosure for this exact frozen Agent Skill
    /// inventory. The generic provider adapter below remains a Review-only
    /// path; Revision transport has its own provider boundary.
    pub fn revision_disclosure(
        &self,
        endpoint: EndpointIdentity,
        binding: RevisionRequestBinding,
        details: RevisionDisclosureDetails,
    ) -> ModelRequestDisclosure {
        ModelRequestDisclosure::revision_with_details(
            endpoint,
            self.outbound_scope(),
            binding,
            details,
        )
    }

    pub fn send_with<A>(
        &self,
        disclosure: &ModelRequestDisclosure,
        authorization: RequestAuthorization,
        adapter: &mut A,
    ) -> Result<(), AgentSkillSendError<A::Error>>
    where
        A: AgentSkillProviderAdapter,
    {
        if !self.inventory_payload_matches()
            || disclosure.operation() != ModelOperation::Review
            || disclosure.scope() != &self.scope
            || adapter.endpoint() != disclosure.endpoint()
            || !authorization.matches(disclosure)
        {
            return Err(AgentSkillSendError::AuthorizationMismatch);
        }
        adapter
            .send(AgentSkillProviderRequest {
                entries: &self.entries,
            })
            .map_err(AgentSkillSendError::Adapter)
    }
}

impl fmt::Debug for AgentSkillRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentSkillRequest")
            .field("inventory", self.inventory())
            .finish_non_exhaustive()
    }
}

/// The single Agent Skill relative-path normalizer, shared with `review.rs`
/// so anchor paths and the outbound inventory cannot drift apart.
pub(crate) fn normalize_relative_path(raw: &str) -> Result<String, AgentSkillInventoryError> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(AgentSkillInventoryError::InvalidRelativePath);
    }
    let path = raw.replace('\\', "/");
    if path.starts_with('/')
        || path
            .as_bytes()
            .get(1)
            .is_some_and(|character| *character == b':')
    {
        return Err(AgentSkillInventoryError::InvalidRelativePath);
    }

    let mut normalized = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => return Err(AgentSkillInventoryError::InvalidRelativePath),
            component => normalized.push(component),
        }
    }
    if normalized.is_empty() {
        return Err(AgentSkillInventoryError::InvalidRelativePath);
    }
    if normalized[0]
        .as_bytes()
        .get(1)
        .is_some_and(|character| *character == b':')
    {
        return Err(AgentSkillInventoryError::InvalidRelativePath);
    }
    Ok(normalized.join("/"))
}

trait NormalizedRelativePath {
    fn normalized_relative_path(&self) -> &str;
}

impl NormalizedRelativePath for AgentSkillFile {
    fn normalized_relative_path(&self) -> &str {
        &self.normalized_relative_path
    }
}

impl NormalizedRelativePath for AgentSkillOmission {
    fn normalized_relative_path(&self) -> &str {
        &self.normalized_relative_path
    }
}

fn compare_normalized_paths(
    left: &impl NormalizedRelativePath,
    right: &impl NormalizedRelativePath,
) -> std::cmp::Ordering {
    left.normalized_relative_path()
        .as_bytes()
        .cmp(right.normalized_relative_path().as_bytes())
}

fn validate_file_size(byte_size: u64) -> Result<(), AgentSkillInventoryError> {
    if byte_size > AGENT_SKILL_MAX_FILE_BYTES as u64 {
        Err(AgentSkillInventoryError::FileTooLarge)
    } else {
        Ok(())
    }
}

fn validate_total_size(byte_size: u64) -> Result<(), AgentSkillInventoryError> {
    if byte_size > AGENT_SKILL_MAX_TOTAL_BYTES as u64 {
        Err(AgentSkillInventoryError::AggregateTooLarge)
    } else {
        Ok(())
    }
}

fn sha256_digest(bytes: &[u8]) -> [u8; AGENT_SKILL_SHA256_BYTES] {
    let digest = Sha256::digest(bytes);
    let mut result = [0; AGENT_SKILL_SHA256_BYTES];
    result.copy_from_slice(&digest);
    result
}

/// Encode one source frame as:
/// `u64-be path-length | path UTF-8 bytes | u64-be content-length | raw bytes`.
pub fn encode_length_delimited_frame(
    relative_path: impl AsRef<str>,
    content: &[u8],
) -> Result<Vec<u8>, AgentSkillInventoryError> {
    let path = normalize_relative_path(relative_path.as_ref())?;
    let path_bytes = path.as_bytes();
    let path_length =
        u64::try_from(path_bytes.len()).map_err(|_| AgentSkillInventoryError::ByteSizeOverflow)?;
    let content_length =
        u64::try_from(content.len()).map_err(|_| AgentSkillInventoryError::ByteSizeOverflow)?;
    validate_file_size(content_length)?;
    let capacity = AGENT_SKILL_FRAME_LENGTH_BYTES
        .checked_add(path_bytes.len())
        .and_then(|capacity| capacity.checked_add(AGENT_SKILL_FRAME_LENGTH_BYTES))
        .and_then(|capacity| capacity.checked_add(content.len()))
        .ok_or(AgentSkillInventoryError::ByteSizeOverflow)?;
    let mut frame = Vec::with_capacity(capacity);
    frame.extend_from_slice(&path_length.to_be_bytes());
    frame.extend_from_slice(path_bytes);
    frame.extend_from_slice(&content_length.to_be_bytes());
    frame.extend_from_slice(content);
    Ok(frame)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentSkillInventoryError {
    InvalidRelativePath,
    EmptyInclusionReason,
    EmptyOmissionReason,
    DuplicatePath,
    ByteSizeOverflow,
    FileTooLarge,
    AggregateTooLarge,
    NonUtf8Text,
    InventoryPayloadMismatch,
}

impl fmt::Display for AgentSkillInventoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AgentSkillInventoryError::InvalidRelativePath => {
                formatter.write_str("Agent Skill paths must be normalized relative paths")
            }
            AgentSkillInventoryError::EmptyInclusionReason => {
                formatter.write_str("Agent Skill files require an inclusion reason")
            }
            AgentSkillInventoryError::EmptyOmissionReason => {
                formatter.write_str("omitted Agent Skill files require a reason")
            }
            AgentSkillInventoryError::DuplicatePath => {
                formatter.write_str("Agent Skill inventory paths must be unique")
            }
            AgentSkillInventoryError::ByteSizeOverflow => {
                formatter.write_str("Agent Skill inventory byte size overflowed")
            }
            AgentSkillInventoryError::FileTooLarge => {
                write!(
                    formatter,
                    "Agent Skill file exceeds the {}-byte source limit",
                    AGENT_SKILL_MAX_FILE_BYTES
                )
            }
            AgentSkillInventoryError::AggregateTooLarge => {
                write!(
                    formatter,
                    "Agent Skill package exceeds the {}-byte aggregate source limit",
                    AGENT_SKILL_MAX_TOTAL_BYTES
                )
            }
            AgentSkillInventoryError::NonUtf8Text => {
                formatter.write_str("Agent Skill text content is not valid UTF-8")
            }
            AgentSkillInventoryError::InventoryPayloadMismatch => {
                formatter.write_str("Agent Skill inventory and provider payload do not match")
            }
        }
    }
}

impl std::error::Error for AgentSkillInventoryError {}
