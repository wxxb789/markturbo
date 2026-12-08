//! Provider-independent, read-only Review contracts.
//!
//! The contracts declared here contain no provider, transport, filesystem, or
//! GPUI code. They own the immutable request scope and the small structured
//! result that an application may render. Model output is treated as data:
//! none of these types represent an action, a patch, a tool call, or an
//! executable document. Provider operations live in [`provider`].

pub mod provider;
mod result;
pub mod revision;
mod skill_package;
#[cfg(test)]
mod tests;
mod wire;

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::agent_artifacts::context::SelectedContext;

pub use self::result::{
    ClarificationPriority, ClarificationQuestion, Finding, FindingKind, ReviewDecodeError,
    ReviewDiagnostic, ReviewDiagnosticCode, ReviewModelOutput, ReviewResult, ReviewSections,
    ReviewStatus, ReviewValidationError, StructuredText,
};
pub use self::skill_package::{
    SkillFilePayload, SkillPackage, SkillPackageError, SkillPackageFile, SkillPackageOmission,
    SkillSourceFrame,
};

use self::result::{
    non_empty, validate_finding_count, validate_schema_version, validate_source_quote,
    validate_string_field, validate_text_field,
};
use self::skill_package::validate_skill_package;
use self::wire::{line_count, line_range_for_bytes};

/// The structured response schema used by the first Review implementation.
pub const REVIEW_SCHEMA_VERSION: &str = "review-v1";

/// Review never displays more clarification questions than this.
pub const MAX_CLARIFICATION_QUESTIONS: usize = 5;
/// Maximum number of findings retained in one structured Review.
pub const MAX_REVIEW_FINDINGS: usize = 64;
/// Maximum number of entries in each intent-list section.
pub const MAX_REVIEW_INTENT_LIST_ENTRIES: usize = 32;
/// Maximum UTF-8 byte length of ordinary generated Review prose.
pub const MAX_REVIEW_GENERATED_TEXT_BYTES: usize = 16 * 1024;
/// Maximum UTF-8 byte length of one source quote retained by a Review.
pub const MAX_REVIEW_SOURCE_QUOTE_BYTES: usize = 128 * 1024;
/// Maximum source bytes represented by one Agent Skill file.
///
/// The canonical limit lives in [`crate::model::AGENT_SKILL_MAX_FILE_BYTES`];
/// this alias keeps the document-domain name without restating the number.
pub const MAX_SKILL_FILE_BYTES: u64 = crate::model::AGENT_SKILL_MAX_FILE_BYTES as u64;
/// Maximum source bytes represented by one Agent Skill package.
///
/// The canonical limit lives in [`crate::model::AGENT_SKILL_MAX_TOTAL_BYTES`].
pub const MAX_SKILL_PACKAGE_BYTES: u64 = crate::model::AGENT_SKILL_MAX_TOTAL_BYTES as u64;

/// The kind of artifact the reviewer should understand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactLens {
    Prompt,
    Specification,
    Plan,
    AgentInstructions,
    AgentSkill,
}

impl ArtifactLens {
    /// The stable label used in disclosures and diagnostics.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Prompt => "Prompt",
            Self::Specification => "Specification",
            Self::Plan => "Plan",
            Self::AgentInstructions => "Agent Instructions",
            Self::AgentSkill => "Agent Skill",
        }
    }

    /// A deliberately conservative, filesystem-free default.
    pub const fn default_lens() -> Self {
        Self::Prompt
    }

    /// Infer a lens from a path without reading it. The caller can always
    /// replace this inferred value before constructing a request.
    pub fn infer_from_path(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if name == "skill.md" {
            return Self::AgentSkill;
        }
        if matches!(name.as_str(), "agents.md" | "claude.md" | "claude.local.md")
            || name.ends_with(".instructions.md")
            || name.contains("rule")
        {
            return Self::AgentInstructions;
        }
        if name.contains("plan") || name.contains("roadmap") {
            return Self::Plan;
        }
        if name.contains("spec") || name.contains("requirement") {
            return Self::Specification;
        }
        Self::Prompt
    }
}

/// A checked, half-open byte range into one source value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    pub const fn new(start: u64, end: u64) -> Result<Self, ReviewValidationError> {
        if start > end {
            return Err(ReviewValidationError::InvalidByteRange { start, end });
        }
        Ok(Self { start, end })
    }

    pub const fn empty(at: u64) -> Self {
        Self { start: at, end: at }
    }

    pub const fn len(self) -> u64 {
        self.end - self.start
    }

    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub const fn contains(self, other: Self) -> bool {
        self.start <= other.start && other.end <= self.end
    }

    pub(super) fn validate(self, source_len: u64) -> Result<(), ReviewValidationError> {
        if self.start > self.end || self.end > source_len {
            return Err(ReviewValidationError::RangeOutsideSource {
                start: self.start,
                end: self.end,
                source_len,
            });
        }
        Ok(())
    }
}

/// A stable source location. Byte ranges are preferred; line ranges are
/// useful when a provider cannot preserve byte offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceLocation {
    ByteRange { start: u64, end: u64 },
    LineRange { start: u64, end: u64 },
}

impl SourceLocation {
    pub const fn bytes(start: u64, end: u64) -> Self {
        Self::ByteRange { start, end }
    }

    pub const fn lines(start: u64, end: u64) -> Self {
        Self::LineRange { start, end }
    }

    pub(super) fn validate(
        self,
        source: Option<&str>,
        allowed: Option<ByteRange>,
    ) -> Result<(), ReviewValidationError> {
        match self {
            Self::ByteRange { start, end } => {
                let range = ByteRange::new(start, end)?;
                let source_len = source.map_or(u64::MAX, |source| source.len() as u64);
                if source.is_some() {
                    range.validate(source_len)?;
                    if let Some(source) = source {
                        let byte_start = usize::try_from(start).map_err(|_| {
                            ReviewValidationError::RangeOutsideSource {
                                start,
                                end,
                                source_len,
                            }
                        })?;
                        let byte_end = usize::try_from(end).map_err(|_| {
                            ReviewValidationError::RangeOutsideSource {
                                start,
                                end,
                                source_len,
                            }
                        })?;
                        if !source.is_char_boundary(byte_start)
                            || !source.is_char_boundary(byte_end)
                        {
                            return Err(ReviewValidationError::RangeNotUtf8Boundary { start, end });
                        }
                    }
                }
                if let Some(allowed) = allowed
                    && !allowed.contains(range)
                {
                    return Err(ReviewValidationError::AnchorOutsideSelection);
                }
            }
            Self::LineRange { start, end } => {
                if start == 0 || start > end {
                    return Err(ReviewValidationError::InvalidLineRange { start, end });
                }
                if let Some(source) = source {
                    let last_line = line_count(source);
                    if end > last_line {
                        return Err(ReviewValidationError::LineOutsideSource {
                            start,
                            end,
                            last_line,
                        });
                    }
                    if let Some(allowed) = allowed {
                        let allowed_lines = line_range_for_bytes(source, allowed);
                        if start < *allowed_lines.start() || end > *allowed_lines.end() {
                            return Err(ReviewValidationError::AnchorOutsideSelection);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// A finding anchor that cannot silently invent a source location.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SourceAnchor {
    Document {
        location: SourceLocation,
    },
    AgentSkillFile {
        path: String,
        location: SourceLocation,
    },
    DocumentWide,
}

impl SourceAnchor {
    pub const fn document(location: SourceLocation) -> Self {
        Self::Document { location }
    }

    pub const fn document_wide() -> Self {
        Self::DocumentWide
    }

    pub fn agent_skill_file(
        path: impl AsRef<str>,
        location: SourceLocation,
    ) -> Result<Self, ReviewValidationError> {
        Ok(Self::AgentSkillFile {
            path: normalize_relative_path(path.as_ref())?,
            location,
        })
    }
}

/// The exact input scope disclosed for one Review request.
///
/// A selection is intentionally marked as missing surrounding context. There
/// is no Effective Agent Context variant here; Goal 08 owns that boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewScope {
    Document,
    Selection {
        range: ByteRange,
        missing_context: bool,
    },
    AgentSkillPackage,
}

impl ReviewScope {
    pub const fn document() -> Self {
        Self::Document
    }

    pub fn selection(range: ByteRange) -> Self {
        Self::Selection {
            range,
            missing_context: true,
        }
    }

    pub const fn agent_skill_package() -> Self {
        Self::AgentSkillPackage
    }

    pub const fn is_selection(self) -> bool {
        matches!(self, Self::Selection { .. })
    }

    pub const fn missing_context(self) -> bool {
        matches!(
            self,
            Self::Selection {
                missing_context: true,
                ..
            }
        )
    }

    pub const fn kind(self) -> ReviewScopeKind {
        match self {
            Self::Document => ReviewScopeKind::Document,
            Self::Selection { .. } => ReviewScopeKind::Selection,
            Self::AgentSkillPackage => ReviewScopeKind::AgentSkillPackage,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewScopeKind {
    Document,
    Selection,
    AgentSkillPackage,
}

/// The source identity captured before Review leaves the application thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSnapshot {
    pub revision: u64,
    pub source_generation: u64,
}

impl SourceSnapshot {
    pub const fn new(revision: u64, source_generation: u64) -> Self {
        Self {
            revision,
            source_generation,
        }
    }

    pub const fn matches(self, other: Self) -> bool {
        self.revision == other.revision && self.source_generation == other.source_generation
    }
}

impl Default for SourceSnapshot {
    fn default() -> Self {
        Self::new(0, 0)
    }
}

/// The source supplied to a Review request. The document form carries the
/// full in-memory source even for a selection so anchors can be checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewSource {
    Document {
        text: String,
        #[serde(default)]
        path: Option<String>,
    },
    AgentSkillPackage {
        package: SkillPackage,
    },
}

impl ReviewSource {
    pub fn document(text: impl Into<String>) -> Self {
        Self::Document {
            text: text.into(),
            path: None,
        }
    }

    pub fn document_at(text: impl Into<String>, path: impl Into<String>) -> Self {
        Self::Document {
            text: text.into(),
            path: Some(path.into()),
        }
    }

    pub fn agent_skill_package(package: SkillPackage) -> Self {
        Self::AgentSkillPackage { package }
    }

    pub fn package(&self) -> Option<&SkillPackage> {
        match self {
            Self::Document { .. } => None,
            Self::AgentSkillPackage { package } => Some(package),
        }
    }
}

/// A frozen, provider-independent Review request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewRequest {
    pub lens: ArtifactLens,
    pub scope: ReviewScope,
    pub source: ReviewSource,
    pub snapshot: SourceSnapshot,
    /// Explicitly selected, frozen instructions; never part of the editable source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_agent_context: Option<SelectedContext>,
}

impl ReviewRequest {
    pub fn decode_json(input: &str) -> Result<Self, ReviewDecodeError> {
        let request: Self = serde_json::from_str(input)
            .map_err(|error| ReviewDecodeError::Serde(error.classify()))?;
        request.validate().map_err(ReviewDecodeError::Validation)?;
        Ok(request)
    }

    pub fn new(
        lens: ArtifactLens,
        scope: ReviewScope,
        source: ReviewSource,
        snapshot: SourceSnapshot,
    ) -> Result<Self, ReviewValidationError> {
        let request = Self {
            lens,
            scope,
            source,
            snapshot,
            effective_agent_context: None,
        };
        request.validate()?;
        Ok(request)
    }

    pub fn document(
        lens: ArtifactLens,
        text: impl Into<String>,
        snapshot: SourceSnapshot,
    ) -> Result<Self, ReviewValidationError> {
        Self::new(
            lens,
            ReviewScope::Document,
            ReviewSource::document(text),
            snapshot,
        )
    }

    pub fn selection(
        lens: ArtifactLens,
        text: impl Into<String>,
        range: ByteRange,
        snapshot: SourceSnapshot,
    ) -> Result<Self, ReviewValidationError> {
        Self::new(
            lens,
            ReviewScope::selection(range),
            ReviewSource::document(text),
            snapshot,
        )
    }

    pub fn agent_skill(
        package: SkillPackage,
        snapshot: SourceSnapshot,
    ) -> Result<Self, ReviewValidationError> {
        Self::new(
            ArtifactLens::AgentSkill,
            ReviewScope::AgentSkillPackage,
            ReviewSource::AgentSkillPackage { package },
            snapshot,
        )
    }

    /// Attach an explicit nonempty selection to a whole document or Agent Skill Review.
    /// Context resolution itself grants neither consent nor outbound authority.
    pub fn with_effective_agent_context(
        mut self,
        context: SelectedContext,
    ) -> Result<Self, ReviewValidationError> {
        self.effective_agent_context = Some(context);
        self.validate()?;
        Ok(self)
    }

    pub fn validate(&self) -> Result<(), ReviewValidationError> {
        if let Some(context) = &self.effective_agent_context {
            if !matches!(
                self.scope,
                ReviewScope::Document | ReviewScope::AgentSkillPackage
            ) {
                return Err(ReviewValidationError::EffectiveContextRequiresWholeArtifact);
            }
            if context.is_empty() {
                return Err(ReviewValidationError::EmptyEffectiveContext);
            }
        }
        match (&self.scope, &self.source) {
            (ReviewScope::Document, ReviewSource::Document { .. }) => {}
            (
                ReviewScope::Selection {
                    range,
                    missing_context,
                },
                ReviewSource::Document { text, .. },
            ) => {
                if !missing_context {
                    return Err(ReviewValidationError::SelectionContextNotMarkedMissing);
                }
                range.validate(text.len() as u64)?;
                let start = usize::try_from(range.start).map_err(|_| {
                    ReviewValidationError::RangeOutsideSource {
                        start: range.start,
                        end: range.end,
                        source_len: text.len() as u64,
                    }
                })?;
                let end = usize::try_from(range.end).map_err(|_| {
                    ReviewValidationError::RangeOutsideSource {
                        start: range.start,
                        end: range.end,
                        source_len: text.len() as u64,
                    }
                })?;
                if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                    return Err(ReviewValidationError::RangeNotUtf8Boundary {
                        start: range.start,
                        end: range.end,
                    });
                }
            }
            (ReviewScope::AgentSkillPackage, ReviewSource::AgentSkillPackage { package }) => {
                validate_skill_package(package)?;
            }
            (ReviewScope::AgentSkillPackage, ReviewSource::Document { .. }) => {
                return Err(ReviewValidationError::ScopeSourceMismatch);
            }
            (_, ReviewSource::AgentSkillPackage { .. }) => {
                return Err(ReviewValidationError::ScopeSourceMismatch);
            }
        }
        if self.lens == ArtifactLens::AgentSkill
            && !matches!(self.scope, ReviewScope::AgentSkillPackage)
        {
            return Err(ReviewValidationError::LensScopeMismatch);
        }
        if self.lens != ArtifactLens::AgentSkill
            && matches!(self.scope, ReviewScope::AgentSkillPackage)
        {
            return Err(ReviewValidationError::LensScopeMismatch);
        }
        Ok(())
    }

    /// The editable source bytes covered by this request, excluding context
    /// evidence and provider protocol framing. Anchors and Revision always use
    /// this source identity, never a concatenated instruction chain.
    pub fn outbound_bytes(&self) -> Result<Vec<u8>, ReviewValidationError> {
        match (&self.scope, &self.source) {
            (ReviewScope::Document, ReviewSource::Document { text, .. }) => {
                Ok(text.as_bytes().to_vec())
            }
            (ReviewScope::Selection { range, .. }, ReviewSource::Document { text, .. }) => Ok(text
                .get(range.start as usize..range.end as usize)
                .map_or_else(Vec::new, |slice| slice.as_bytes().to_vec())),
            (ReviewScope::AgentSkillPackage, ReviewSource::AgentSkillPackage { package }) => {
                package
                    .framed_bytes()
                    .map_err(|error| ReviewValidationError::InvalidSkillPackage(error.to_string()))
            }
            _ => Ok(Vec::new()),
        }
    }

    pub fn outbound_text(&self) -> Option<&str> {
        match (&self.scope, &self.source) {
            (ReviewScope::Document, ReviewSource::Document { text, .. }) => Some(text),
            (ReviewScope::Selection { range, .. }, ReviewSource::Document { text, .. }) => {
                text.get(range.start as usize..range.end as usize)
            }
            _ => None,
        }
    }
}

/// Reuse the one package normalizer; anchors and inventory entries share the
/// same rule, and only the error taxonomy differs.
pub(super) fn normalize_relative_path(raw: &str) -> Result<String, ReviewValidationError> {
    crate::model::normalize_relative_path(raw)
        .map_err(|_| ReviewValidationError::AnchorPathNotNormalized)
}
