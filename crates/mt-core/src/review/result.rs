//! Structured Review model output, lifecycle result envelope, and validation
//! diagnostics.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::wire::{ReviewModelOutputWire, validate_document_anchor, validate_package_anchor};
use super::{
    MAX_CLARIFICATION_QUESTIONS, MAX_REVIEW_FINDINGS, MAX_REVIEW_GENERATED_TEXT_BYTES,
    MAX_REVIEW_INTENT_LIST_ENTRIES, MAX_REVIEW_SOURCE_QUOTE_BYTES, REVIEW_SCHEMA_VERSION,
    ReviewRequest, ReviewScope, ReviewSource, SourceAnchor, SourceSnapshot,
};

/// Inert prose supplied by a model. It has no rendering or execution API.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StructuredText(String);

impl StructuredText {
    pub fn new(text: impl Into<String>) -> Result<Self, ReviewValidationError> {
        let text = text.into();
        let text = non_empty(text, "structured text")?;
        if text.len() > MAX_REVIEW_GENERATED_TEXT_BYTES {
            return Err(ReviewValidationError::TextTooLarge {
                field: "structured text",
                byte_size: text.len(),
                limit: MAX_REVIEW_GENERATED_TEXT_BYTES,
            });
        }
        Ok(Self(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl From<String> for StructuredText {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for StructuredText {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for StructuredText {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The “What I understand” sections shown before findings and questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewSections {
    pub stated_goal: StructuredText,
    pub relevant_context: Vec<StructuredText>,
    pub constraints: Vec<StructuredText>,
    pub non_goals: Vec<StructuredText>,
    pub expected_deliverable: StructuredText,
    pub success_evidence: Vec<StructuredText>,
    pub inferred_assumptions: Vec<StructuredText>,
    pub unresolved_decisions: Vec<StructuredText>,
}

impl ReviewSections {
    pub fn validate(&self) -> Result<(), ReviewValidationError> {
        validate_text_field(&self.stated_goal, "understood_intent.stated_goal")?;
        validate_text_field(
            &self.expected_deliverable,
            "understood_intent.expected_deliverable",
        )?;
        for (field, list) in [
            ("understood_intent.relevant_context", &self.relevant_context),
            ("understood_intent.constraints", &self.constraints),
            ("understood_intent.non_goals", &self.non_goals),
            ("understood_intent.success_evidence", &self.success_evidence),
            (
                "understood_intent.inferred_assumptions",
                &self.inferred_assumptions,
            ),
            (
                "understood_intent.unresolved_decisions",
                &self.unresolved_decisions,
            ),
        ] {
            validate_intent_list(field, list)?;
            for text in list.iter() {
                validate_text_field(text, field)?;
            }
        }
        Ok(())
    }
}

/// Whether a finding is directly stated by the source or inferred by the
/// reviewer. The distinction is explicit so the UI cannot collapse the two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Source,
    #[serde(alias = "source_statement")]
    SourceStatement,
    Inference,
}

/// One grounded, non-mutating Review finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub kind: FindingKind,
    pub text: StructuredText,
    pub anchor: SourceAnchor,
}

impl Finding {
    pub fn source(text: impl Into<StructuredText>, anchor: SourceAnchor) -> Self {
        Self {
            kind: FindingKind::Source,
            text: text.into(),
            anchor,
        }
    }

    pub fn inference(text: impl Into<StructuredText>, anchor: SourceAnchor) -> Self {
        Self {
            kind: FindingKind::Inference,
            text: text.into(),
            anchor,
        }
    }
}

/// Explicit question priority, retained in the structured result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClarificationPriority {
    Critical,
    High,
    Medium,
    Low,
}

/// One question whose answer could materially change the requested outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClarificationQuestion {
    pub question: StructuredText,
    pub priority: ClarificationPriority,
    #[serde(deserialize_with = "deserialize_required_option")]
    pub impact: Option<StructuredText>,
}

impl ClarificationQuestion {
    pub fn new(question: impl Into<StructuredText>, priority: ClarificationPriority) -> Self {
        Self {
            question: question.into(),
            priority,
            impact: None,
        }
    }
}

fn deserialize_required_option<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::deserialize(deserializer)
}

/// Strict provider response schema. It contains no status, mutation, apply,
/// tool, or UI-action field; those belong to the application boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewModelOutput {
    pub schema_version: String,
    pub scope: ReviewScope,
    pub understood_intent: ReviewSections,
    pub findings: Vec<Finding>,
    pub clarification_questions: Vec<ClarificationQuestion>,
}

impl<'de> Deserialize<'de> for ReviewModelOutput {
    fn deserialize<D>(_: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Err(serde::de::Error::custom(
            "ReviewModelOutput must be decoded with its frozen ReviewRequest",
        ))
    }
}

impl ReviewModelOutput {
    /// Alias matching the terminology used by the application boundary.
    pub fn decode(input: &str, request: &ReviewRequest) -> Result<Self, ReviewDecodeError> {
        ReviewModelOutputWire::decode_json(input)?
            .into_output(request)
            .map_err(ReviewDecodeError::Validation)
    }

    /// Decode the provider wire format against its frozen source request.
    ///
    /// Provider locations are quotes, never direct byte or line positions;
    /// the returned anchor is derived locally from `request`.
    pub fn decode_json(input: &str, request: &ReviewRequest) -> Result<Self, ReviewDecodeError> {
        Self::decode(input, request)
    }

    pub fn validate_shape(&self) -> Result<(), ReviewValidationError> {
        validate_schema_version(&self.schema_version)?;
        if self.schema_version != REVIEW_SCHEMA_VERSION {
            return Err(ReviewValidationError::UnsupportedSchemaVersion(
                self.schema_version.clone(),
            ));
        }
        self.understood_intent.validate()?;
        validate_finding_count(self.findings.len())?;
        for finding in &self.findings {
            match finding.kind {
                FindingKind::Source | FindingKind::SourceStatement => {
                    validate_source_quote(&finding.text)?;
                }
                FindingKind::Inference => {
                    validate_text_field(&finding.text, "finding.text")?;
                }
            }
        }
        if self.clarification_questions.len() > MAX_CLARIFICATION_QUESTIONS {
            return Err(ReviewValidationError::TooManyClarificationQuestions {
                count: self.clarification_questions.len(),
                max: MAX_CLARIFICATION_QUESTIONS,
            });
        }
        for question in &self.clarification_questions {
            validate_text_field(&question.question, "clarification_questions.question")?;
            if let Some(impact) = &question.impact {
                validate_text_field(impact, "clarification_questions.impact")?;
            }
        }
        if !self.scope.missing_context() && matches!(self.scope, ReviewScope::Selection { .. }) {
            return Err(ReviewValidationError::SelectionContextNotMarkedMissing);
        }
        Ok(())
    }

    /// Full validation against the frozen request. A response is not
    /// renderable until this check succeeds.
    pub fn validate_against(&self, request: &ReviewRequest) -> Result<(), ReviewValidationError> {
        request.validate()?;
        self.validate_shape()?;
        if self.scope != request.scope {
            return Err(ReviewValidationError::ResultScopeMismatch);
        }
        match (&request.source, &request.scope) {
            (ReviewSource::Document { text, .. }, ReviewScope::Document) => {
                for finding in &self.findings {
                    validate_document_anchor(&finding.anchor, text, None)?;
                }
            }
            (ReviewSource::Document { text, .. }, ReviewScope::Selection { range, .. }) => {
                for finding in &self.findings {
                    validate_document_anchor(&finding.anchor, text, Some(*range))?;
                }
            }
            (ReviewSource::AgentSkillPackage { package }, ReviewScope::AgentSkillPackage) => {
                for finding in &self.findings {
                    validate_package_anchor(&finding.anchor, package)?;
                }
            }
            _ => return Err(ReviewValidationError::ScopeSourceMismatch),
        }
        Ok(())
    }

    pub fn sections(&self) -> &ReviewSections {
        &self.understood_intent
    }
}

/// Application-owned lifecycle state for a Review result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Ready,
    Stale,
    Diagnostic,
}

/// Diagnostics are status, not model content. They are safe to show when no
/// provider is configured or a response is cancelled, timed out, malformed,
/// oversized, or unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDiagnosticCode {
    NoProvider,
    Cancelled,
    Timeout,
    MalformedResponse,
    OversizedPayload,
    Unavailable,
    EmptySelection,
    InvalidRequest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewDiagnostic {
    pub code: ReviewDiagnosticCode,
    pub message: StructuredText,
}

impl ReviewDiagnostic {
    pub fn new(code: ReviewDiagnosticCode, message: impl Into<StructuredText>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// The rendered result envelope. Stale results retain their inert structured
/// output for inspection, but callers must not present them as current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewResult {
    pub status: ReviewStatus,
    pub snapshot: SourceSnapshot,
    pub output: Option<ReviewModelOutput>,
    pub diagnostic: Option<ReviewDiagnostic>,
}

impl<'de> Deserialize<'de> for ReviewResult {
    fn deserialize<D>(_: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        Err(serde::de::Error::custom(
            "ReviewResult must be constructed from a validated ReviewRequest",
        ))
    }
}

impl ReviewResult {
    pub fn ready(
        request: &ReviewRequest,
        output: ReviewModelOutput,
    ) -> Result<Self, ReviewValidationError> {
        output.validate_against(request)?;
        Ok(Self {
            status: ReviewStatus::Ready,
            snapshot: request.snapshot,
            output: Some(output),
            diagnostic: None,
        })
    }

    pub fn stale(
        request: &ReviewRequest,
        output: ReviewModelOutput,
    ) -> Result<Self, ReviewValidationError> {
        output.validate_against(request)?;
        Ok(Self {
            status: ReviewStatus::Stale,
            snapshot: request.snapshot,
            output: Some(output),
            diagnostic: None,
        })
    }

    pub fn diagnostic(snapshot: SourceSnapshot, diagnostic: ReviewDiagnostic) -> Self {
        Self {
            status: ReviewStatus::Diagnostic,
            snapshot,
            output: None,
            diagnostic: Some(diagnostic),
        }
    }

    /// Decode a provider response with full-schema validation. It is
    /// intentionally impossible to obtain a partially trusted output.
    pub fn decode_json(
        input: &str,
        request: &ReviewRequest,
    ) -> Result<ReviewModelOutput, ReviewDecodeError> {
        ReviewModelOutput::decode_json(input, request)
    }

    pub fn validate(&self, request: &ReviewRequest) -> Result<(), ReviewValidationError> {
        match (self.status, &self.output, &self.diagnostic) {
            (ReviewStatus::Ready | ReviewStatus::Stale, Some(output), None) => {
                output.validate_against(request)
            }
            (ReviewStatus::Diagnostic, None, Some(diagnostic)) => {
                validate_text(&diagnostic.message)
            }
            _ => Err(ReviewValidationError::InvalidResultState),
        }
    }

    /// Retain the same immutable output while changing only its application
    /// status when a newer source snapshot is observed.
    pub fn with_current_snapshot(mut self, current: SourceSnapshot) -> Self {
        if self.status != ReviewStatus::Diagnostic && !self.snapshot.matches(current) {
            self.status = ReviewStatus::Stale;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewDecodeError {
    Serde(serde_json::error::Category),
    Validation(ReviewValidationError),
}

impl fmt::Display for ReviewDecodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Serde(category) => write!(formatter, "invalid Review JSON: {category:?}"),
            Self::Validation(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ReviewDecodeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewValidationError {
    EmptyText(&'static str),
    TextTooLarge {
        field: &'static str,
        byte_size: usize,
        limit: usize,
    },
    InvalidByteRange {
        start: u64,
        end: u64,
    },
    RangeOutsideSource {
        start: u64,
        end: u64,
        source_len: u64,
    },
    RangeNotUtf8Boundary {
        start: u64,
        end: u64,
    },
    InvalidLineRange {
        start: u64,
        end: u64,
    },
    LineOutsideSource {
        start: u64,
        end: u64,
        last_line: u64,
    },
    AnchorOutsideSelection,
    AnchorOutsideSource,
    AnchorQuoteAbsent,
    AnchorQuoteAmbiguous,
    SourceFindingRequiresQuote,
    AnchorPathNotInPackage(String),
    AnchorPathNotNormalized,
    SelectionContextNotMarkedMissing,
    EffectiveContextRequiresWholeArtifact,
    EmptyEffectiveContext,
    ScopeSourceMismatch,
    LensScopeMismatch,
    ResultScopeMismatch,
    InvalidSkillPackage(String),
    UnsupportedSchemaVersion(String),
    TooManyClarificationQuestions {
        count: usize,
        max: usize,
    },
    TooManyFindings {
        count: usize,
        max: usize,
    },
    TooManyIntentListEntries {
        field: &'static str,
        count: usize,
        max: usize,
    },
    InvalidResultState,
}

impl fmt::Display for ReviewValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyText(field) => write!(formatter, "{field} must not be empty"),
            Self::TextTooLarge {
                field,
                byte_size,
                limit,
            } => write!(
                formatter,
                "{field} is {byte_size} UTF-8 bytes; maximum is {limit}"
            ),
            Self::InvalidByteRange { start, end } => {
                write!(formatter, "invalid byte range {start}..{end}")
            }
            Self::RangeOutsideSource {
                start,
                end,
                source_len,
            } => write!(
                formatter,
                "byte range {start}..{end} exceeds source length {source_len}"
            ),
            Self::RangeNotUtf8Boundary { start, end } => {
                write!(
                    formatter,
                    "byte range {start}..{end} is not on UTF-8 boundaries"
                )
            }
            Self::InvalidLineRange { start, end } => {
                write!(formatter, "invalid 1-based line range {start}..{end}")
            }
            Self::LineOutsideSource {
                start,
                end,
                last_line,
            } => write!(
                formatter,
                "line range {start}..{end} exceeds last source line {last_line}"
            ),
            Self::AnchorOutsideSelection => {
                formatter.write_str("source anchor falls outside the selected range")
            }
            Self::AnchorOutsideSource => formatter.write_str("source anchor is outside the source"),
            Self::AnchorQuoteAbsent => {
                formatter.write_str("source anchor quote is absent from the frozen source")
            }
            Self::AnchorQuoteAmbiguous => {
                formatter.write_str("source anchor quote is not unique in the frozen source")
            }
            Self::SourceFindingRequiresQuote => {
                formatter.write_str("source findings require a locally resolved source quote")
            }
            Self::AnchorPathNotInPackage(path) => {
                write!(
                    formatter,
                    "source anchor path is not in the Agent Skill package: {path}"
                )
            }
            Self::AnchorPathNotNormalized => {
                formatter.write_str("source anchor path is not normalized")
            }
            Self::SelectionContextNotMarkedMissing => formatter
                .write_str("selection Review must mark surrounding document context as missing"),
            Self::EffectiveContextRequiresWholeArtifact => formatter.write_str(
                "effective context requires document or Agent Skill package Review scope",
            ),
            Self::EmptyEffectiveContext => {
                formatter.write_str("effective context must explicitly select at least one source")
            }
            Self::ScopeSourceMismatch => {
                formatter.write_str("Review scope and source do not match")
            }
            Self::LensScopeMismatch => {
                formatter.write_str("artifact lens and Review scope do not match")
            }
            Self::ResultScopeMismatch => {
                formatter.write_str("result scope does not match request scope")
            }
            Self::InvalidSkillPackage(message) => {
                write!(formatter, "invalid Agent Skill package: {message}")
            }
            Self::UnsupportedSchemaVersion(version) => {
                write!(formatter, "unsupported Review schema version: {version}")
            }
            Self::TooManyClarificationQuestions { count, max } => {
                write!(
                    formatter,
                    "Review contains {count} clarification questions; maximum is {max}"
                )
            }
            Self::TooManyFindings { count, max } => {
                write!(
                    formatter,
                    "findings contains {count} items; maximum is {max}"
                )
            }
            Self::TooManyIntentListEntries { field, count, max } => write!(
                formatter,
                "{field} contains {count} entries; maximum is {max}"
            ),
            Self::InvalidResultState => formatter.write_str("invalid Review result status payload"),
        }
    }
}

impl std::error::Error for ReviewValidationError {}

fn validate_text(text: &StructuredText) -> Result<(), ReviewValidationError> {
    validate_text_field(text, "structured text")
}

pub(super) fn validate_text_field(
    text: &StructuredText,
    field: &'static str,
) -> Result<(), ReviewValidationError> {
    validate_string_field_with_limit(text.as_str(), field, MAX_REVIEW_GENERATED_TEXT_BYTES)
}

pub(super) fn validate_source_quote(text: &StructuredText) -> Result<(), ReviewValidationError> {
    validate_string_field_with_limit(
        text.as_str(),
        "finding.anchor.quote",
        MAX_REVIEW_SOURCE_QUOTE_BYTES,
    )
}

pub(super) fn validate_string_field(
    value: &str,
    field: &'static str,
) -> Result<(), ReviewValidationError> {
    validate_string_field_with_limit(value, field, MAX_REVIEW_GENERATED_TEXT_BYTES)
}

fn validate_string_field_with_limit(
    value: &str,
    field: &'static str,
    limit: usize,
) -> Result<(), ReviewValidationError> {
    if value.trim().is_empty() {
        return Err(ReviewValidationError::EmptyText(field));
    }
    if value.len() > limit {
        return Err(ReviewValidationError::TextTooLarge {
            field,
            byte_size: value.len(),
            limit,
        });
    }
    Ok(())
}

pub(super) fn validate_schema_version(value: &str) -> Result<(), ReviewValidationError> {
    if value.len() > MAX_REVIEW_GENERATED_TEXT_BYTES {
        return Err(ReviewValidationError::TextTooLarge {
            field: "schema_version",
            byte_size: value.len(),
            limit: MAX_REVIEW_GENERATED_TEXT_BYTES,
        });
    }
    Ok(())
}

pub(super) fn validate_finding_count(count: usize) -> Result<(), ReviewValidationError> {
    if count > MAX_REVIEW_FINDINGS {
        return Err(ReviewValidationError::TooManyFindings {
            count,
            max: MAX_REVIEW_FINDINGS,
        });
    }
    Ok(())
}

fn validate_intent_list(
    field: &'static str,
    values: &[StructuredText],
) -> Result<(), ReviewValidationError> {
    if values.len() > MAX_REVIEW_INTENT_LIST_ENTRIES {
        return Err(ReviewValidationError::TooManyIntentListEntries {
            field,
            count: values.len(),
            max: MAX_REVIEW_INTENT_LIST_ENTRIES,
        });
    }
    Ok(())
}

pub(super) fn non_empty(
    value: String,
    field: &'static str,
) -> Result<String, ReviewValidationError> {
    if value.trim().is_empty() {
        Err(ReviewValidationError::EmptyText(field))
    } else {
        Ok(value)
    }
}
