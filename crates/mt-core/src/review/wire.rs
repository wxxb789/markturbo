//! Quote anchor resolution, source location validation, and untrusted wire
//! decoding for Review responses.

use serde::Deserialize;

use super::{
    ByteRange, ClarificationQuestion, Finding, FindingKind, MAX_CLARIFICATION_QUESTIONS,
    REVIEW_SCHEMA_VERSION, ReviewDecodeError, ReviewModelOutput, ReviewRequest, ReviewScope,
    ReviewSections, ReviewSource, ReviewValidationError, SkillFilePayload, SkillPackage,
    SourceAnchor, SourceLocation, StructuredText, normalize_relative_path, validate_finding_count,
    validate_schema_version, validate_source_quote, validate_string_field, validate_text_field,
};

/// The untrusted provider wire shape. Provider locations are deliberately not
/// trusted: every localized finding supplies a unique source quote, and
/// the immutable request derives the renderable byte range locally.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewModelOutputWire {
    schema_version: String,
    scope: ReviewScope,
    understood_intent: ReviewSections,
    findings: Vec<ReviewFindingWire>,
    clarification_questions: Vec<ClarificationQuestion>,
}

impl ReviewModelOutputWire {
    pub(super) fn decode_json(input: &str) -> Result<Self, ReviewDecodeError> {
        let output: Self = serde_json::from_str(input)
            .map_err(|error| ReviewDecodeError::Serde(error.classify()))?;
        output
            .validate_shape()
            .map_err(ReviewDecodeError::Validation)?;
        Ok(output)
    }

    fn validate_shape(&self) -> Result<(), ReviewValidationError> {
        validate_schema_version(&self.schema_version)?;
        if self.schema_version != REVIEW_SCHEMA_VERSION {
            return Err(ReviewValidationError::UnsupportedSchemaVersion(
                self.schema_version.clone(),
            ));
        }
        self.understood_intent.validate()?;
        validate_finding_count(self.findings.len())?;
        if self.clarification_questions.len() > MAX_CLARIFICATION_QUESTIONS {
            return Err(ReviewValidationError::TooManyClarificationQuestions {
                count: self.clarification_questions.len(),
                max: MAX_CLARIFICATION_QUESTIONS,
            });
        }
        for finding in &self.findings {
            finding.validate()?;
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

    pub(super) fn into_output(
        self,
        request: &ReviewRequest,
    ) -> Result<ReviewModelOutput, ReviewValidationError> {
        request.validate()?;
        self.validate_shape()?;
        if self.scope != request.scope {
            return Err(ReviewValidationError::ResultScopeMismatch);
        }
        let findings = self
            .findings
            .into_iter()
            .map(|finding| finding.into_finding(request))
            .collect::<Result<Vec<_>, _>>()?;
        let output = ReviewModelOutput {
            schema_version: self.schema_version,
            scope: self.scope,
            understood_intent: self.understood_intent,
            findings,
            clarification_questions: self.clarification_questions,
        };
        output.validate_against(request)?;
        Ok(output)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewFindingWire {
    kind: FindingKind,
    text: StructuredText,
    anchor: ReviewAnchorWire,
}

impl ReviewFindingWire {
    fn validate(&self) -> Result<(), ReviewValidationError> {
        validate_text_field(&self.text, "finding.text")?;
        self.anchor.validate()
    }

    fn into_finding(self, request: &ReviewRequest) -> Result<Finding, ReviewValidationError> {
        let Self { kind, text, anchor } = self;
        let resolved_anchor = anchor.resolve(request)?;
        let text = match kind {
            FindingKind::Source | FindingKind::SourceStatement => resolved_anchor
                .source_quote
                .ok_or(ReviewValidationError::SourceFindingRequiresQuote)?,
            FindingKind::Inference => text,
        };
        Ok(Finding {
            kind,
            text,
            anchor: resolved_anchor.anchor,
        })
    }
}

struct ResolvedReviewAnchor {
    anchor: SourceAnchor,
    source_quote: Option<StructuredText>,
}

struct ResolvedQuote {
    location: SourceLocation,
    source_text: StructuredText,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum ReviewAnchorWire {
    DocumentQuote { quote: StructuredText },
    AgentSkillFileQuote { path: String, quote: StructuredText },
    DocumentWide,
}

impl ReviewAnchorWire {
    fn validate(&self) -> Result<(), ReviewValidationError> {
        match self {
            Self::DocumentQuote { quote } => validate_source_quote(quote),
            Self::AgentSkillFileQuote { path, quote } => {
                validate_string_field(path, "finding.anchor.path")?;
                validate_source_quote(quote)
            }
            Self::DocumentWide => Ok(()),
        }
    }

    fn resolve(
        self,
        request: &ReviewRequest,
    ) -> Result<ResolvedReviewAnchor, ReviewValidationError> {
        match (self, &request.source, request.scope) {
            (
                Self::DocumentQuote { quote },
                ReviewSource::Document { text, .. },
                ReviewScope::Document,
            ) => {
                let resolved = unique_quote_match(text, quote.as_str(), 0)?;
                Ok(ResolvedReviewAnchor {
                    anchor: SourceAnchor::document(resolved.location),
                    source_quote: Some(resolved.source_text),
                })
            }
            (
                Self::DocumentQuote { quote },
                ReviewSource::Document { text, .. },
                ReviewScope::Selection { range, .. },
            ) => {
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
                let resolved = unique_quote_match(&text[start..end], quote.as_str(), range.start)?;
                Ok(ResolvedReviewAnchor {
                    anchor: SourceAnchor::document(resolved.location),
                    source_quote: Some(resolved.source_text),
                })
            }
            (
                Self::AgentSkillFileQuote { path, quote },
                ReviewSource::AgentSkillPackage { package },
                ReviewScope::AgentSkillPackage,
            ) => {
                let normalized = normalize_relative_path(&path)?;
                if normalized != path {
                    return Err(ReviewValidationError::AnchorPathNotNormalized);
                }
                let file = package
                    .files()
                    .iter()
                    .find(|file| file.path == path)
                    .ok_or_else(|| ReviewValidationError::AnchorPathNotInPackage(path.clone()))?;
                let SkillFilePayload::Utf8 { content } = &file.payload else {
                    return Err(ReviewValidationError::AnchorOutsideSource);
                };
                let resolved = unique_quote_match(content, quote.as_str(), 0)?;
                Ok(ResolvedReviewAnchor {
                    anchor: SourceAnchor::agent_skill_file(path, resolved.location)?,
                    source_quote: Some(resolved.source_text),
                })
            }
            (Self::DocumentWide, ReviewSource::Document { .. }, ReviewScope::Document) => {
                Ok(ResolvedReviewAnchor {
                    anchor: SourceAnchor::DocumentWide,
                    source_quote: None,
                })
            }
            (Self::DocumentWide, ReviewSource::Document { .. }, ReviewScope::Selection { .. }) => {
                Err(ReviewValidationError::AnchorOutsideSelection)
            }
            (
                Self::DocumentWide,
                ReviewSource::AgentSkillPackage { .. },
                ReviewScope::AgentSkillPackage,
            ) => Err(ReviewValidationError::AnchorOutsideSource),
            _ => Err(ReviewValidationError::ScopeSourceMismatch),
        }
    }
}

pub(super) fn validate_document_anchor(
    anchor: &SourceAnchor,
    source: &str,
    allowed: Option<ByteRange>,
) -> Result<(), ReviewValidationError> {
    match anchor {
        SourceAnchor::Document { location } => location.validate(Some(source), allowed),
        SourceAnchor::DocumentWide => {
            if allowed.is_some() {
                Err(ReviewValidationError::AnchorOutsideSelection)
            } else {
                Ok(())
            }
        }
        SourceAnchor::AgentSkillFile { .. } => Err(ReviewValidationError::ScopeSourceMismatch),
    }
}

pub(super) fn validate_package_anchor(
    anchor: &SourceAnchor,
    package: &SkillPackage,
) -> Result<(), ReviewValidationError> {
    let (path, location): (&String, SourceLocation) = match anchor {
        SourceAnchor::AgentSkillFile { path, location } => (path, *location),
        SourceAnchor::Document { .. } | SourceAnchor::DocumentWide => {
            return Err(ReviewValidationError::AnchorOutsideSource);
        }
    };
    validate_string_field(path, "finding.anchor.path")?;
    let normalized = normalize_relative_path(path)?;
    if normalized != *path {
        return Err(ReviewValidationError::AnchorPathNotNormalized);
    }
    let file = package
        .files
        .iter()
        .find(|file| file.path == *path)
        .ok_or_else(|| ReviewValidationError::AnchorPathNotInPackage(path.clone()))?;
    match &file.payload {
        SkillFilePayload::Utf8 { content } => location.validate(Some(content), None),
        SkillFilePayload::RawBinary { bytes, .. } => match location {
            SourceLocation::ByteRange { start, end } => {
                ByteRange::new(start, end)?.validate(bytes.len() as u64)
            }
            SourceLocation::LineRange { .. } => Err(ReviewValidationError::AnchorOutsideSource),
        },
        SkillFilePayload::Binary { .. } => Err(ReviewValidationError::AnchorOutsideSource),
    }
}

fn unique_quote_match(
    source: &str,
    quote: &str,
    source_offset: u64,
) -> Result<ResolvedQuote, ReviewValidationError> {
    let exact_candidates = exact_quote_ranges(source, quote);
    let mut candidates = if exact_candidates.is_empty() {
        whitespace_folded_quote_ranges(source, quote)
    } else {
        exact_candidates
    };
    candidates.sort_unstable_by_key(|range| (range.start, range.end));
    candidates.dedup_by(|left, right| left.start == right.start && left.end == right.end);
    let range = match candidates.as_slice() {
        [] => return Err(ReviewValidationError::AnchorQuoteAbsent),
        [range] => range.clone(),
        _ => return Err(ReviewValidationError::AnchorQuoteAmbiguous),
    };
    let source_text = StructuredText::from(&source[range.clone()]);
    let range = contextual_anchor_range(source, range);
    let start = range.start;
    let end = range.end;
    let start = source_offset
        .checked_add(start as u64)
        .ok_or(ReviewValidationError::AnchorOutsideSource)?;
    let end = start
        .checked_add((end - range.start) as u64)
        .ok_or(ReviewValidationError::AnchorOutsideSource)?;
    Ok(ResolvedQuote {
        location: SourceLocation::bytes(start, end),
        source_text,
    })
}

fn contextual_anchor_range(source: &str, quote: std::ops::Range<usize>) -> std::ops::Range<usize> {
    const MAX_CONTEXT_BYTES: usize = 4 * 1024;

    let before = source[..quote.start].rfind("\n\n").map(|index| index + 2);
    let after = source[quote.end..]
        .find("\n\n")
        .map(|index| quote.end + index);
    if before.is_none() && after.is_none() {
        return quote;
    }
    let start = before.unwrap_or(0);
    let end = after.unwrap_or(source.len());
    if end - start <= MAX_CONTEXT_BYTES {
        start..end
    } else {
        quote
    }
}

fn exact_quote_ranges(source: &str, quote: &str) -> Vec<std::ops::Range<usize>> {
    quote_match_starts(source, quote)
        .map(|start| start..start + quote.len())
        .collect()
}

/// Match an anchor quote that preserves every non-whitespace byte but has
/// collapsed each source whitespace run to one space. This accounts for model
/// formatting of line breaks without accepting punctuation, Markdown, or text
/// changes. Ambiguous matches remain invalid.
fn whitespace_folded_quote_ranges(source: &str, quote: &str) -> Vec<std::ops::Range<usize>> {
    let segments: Vec<&str> = quote.split_whitespace().collect();
    if segments.len() < 2 {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for start in quote_match_starts(source, segments[0]) {
        let mut cursor = start + segments[0].len();
        let mut matched = true;
        for segment in &segments[1..] {
            let whitespace_start = cursor;
            while cursor < source.len() {
                let Some(character) = source[cursor..].chars().next() else {
                    break;
                };
                if !character.is_whitespace() {
                    break;
                }
                cursor += character.len_utf8();
            }
            if cursor == whitespace_start || !source[cursor..].starts_with(segment) {
                matched = false;
                break;
            }
            cursor += segment.len();
        }
        if matched {
            candidates.push(start..cursor);
        }
    }
    candidates
}

fn quote_match_starts<'a>(source: &'a str, quote: &'a str) -> impl Iterator<Item = usize> + 'a {
    source
        .char_indices()
        .map(|(start, _)| start)
        .filter(move |&start| source[start..].starts_with(quote))
}

pub(super) fn line_count(source: &str) -> u64 {
    source.lines().count().max(1) as u64
}

pub(super) fn line_range_for_bytes(
    source: &str,
    range: ByteRange,
) -> std::ops::RangeInclusive<u64> {
    let start = range.start.min(source.len() as u64) as usize;
    let end = range.end.min(source.len() as u64) as usize;
    let first = source.as_bytes()[..start]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count() as u64
        + 1;
    // `end` is exclusive. A range ending immediately after a line terminator
    // contains the terminator but not the following line.
    let last_end = if start == end { end } else { end - 1 };
    let last = source.as_bytes()[..last_end]
        .iter()
        .filter(|byte| **byte == b'\n')
        .count() as u64
        + 1;
    first..=last
}
