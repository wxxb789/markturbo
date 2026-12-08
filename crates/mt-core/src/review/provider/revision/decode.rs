//! Strict `revision-v1` wire decoding, offline capture validation, and local
//! proposal/question-coverage validation.

use std::fmt;

use serde::Deserialize;

#[cfg(any(test, feature = "test-support"))]
use crate::model::Provider;
use crate::model::RevisionRequestBinding;
use crate::review as doc_review;
use crate::review::ByteRange;
use crate::review::revision::{
    ChangeId, RevisionChange, RevisionEdit, RevisionLimits, RevisionProposal,
};

use super::super::framing::validate_document_request;
use super::super::{
    REVISION_MAX_ANSWER_BYTES, REVISION_SCHEMA_VERSION, RevisionAnswers, RevisionError,
    RevisionQuestionCoverage, RevisionQuestionCoverageStatus,
};
#[cfg(any(test, feature = "test-support"))]
use super::super::{REVISION_PROMPT_VERSION, ReviewMetadata};

/// A validated, offline-friendly capture of one Revision response.
///
/// This is intentionally narrower than [`super::RevisionTransportResult`]: it
/// does not carry provider metadata or transport state. Owner-operated
/// evaluation tools can use it to validate an already captured `revision-v1`
/// response without preparing credentials, consent, or a network client.
pub struct ValidatedRevisionCapture {
    proposal: RevisionProposal,
    question_coverage: Vec<RevisionQuestionCoverage>,
    binding: RevisionRequestBinding,
}

impl ValidatedRevisionCapture {
    pub fn proposal(&self) -> &RevisionProposal {
        &self.proposal
    }

    pub fn question_coverage(&self) -> &[RevisionQuestionCoverage] {
        &self.question_coverage
    }

    pub const fn binding(&self) -> &RevisionRequestBinding {
        &self.binding
    }

    /// Adapt a decoded, validated offline capture for interaction tests.
    /// This synthetic transport metadata is unavailable to production builds.
    #[cfg(any(test, feature = "test-support"))]
    pub fn into_transport_result_for_test(self) -> super::RevisionTransportResult {
        let metadata = ReviewMetadata::from_response(
            Provider::OpenAiResponses,
            "fixture-model",
            "fixture-model",
        )
        .expect("fixture model identifiers are valid")
        .with_prompt_version(REVISION_PROMPT_VERSION);
        super::RevisionTransportResult::new(self.proposal, self.question_coverage, metadata)
    }
}

impl fmt::Debug for ValidatedRevisionCapture {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ValidatedRevisionCapture")
            .field("proposal", &"<redacted>")
            .field("question_coverage", &"<redacted>")
            .field("binding", &self.binding)
            .finish()
    }
}

/// Validate one owner-local Revision capture with the production decoder.
///
/// No provider, credential, endpoint, or filesystem access occurs here. The
/// request, Review output, and answer states are revalidated before the raw
/// `revision-v1` response is decoded and locally bound to the editable source.
pub fn decode_revision_capture(
    request: &doc_review::ReviewRequest,
    review_output: &doc_review::ReviewModelOutput,
    answers: &RevisionAnswers,
    raw_response: &str,
) -> Result<ValidatedRevisionCapture, RevisionError> {
    validate_document_request(request).map_err(|_| RevisionError::InvalidRequest)?;
    review_output
        .validate_against(request)
        .map_err(|_| RevisionError::InvalidRequest)?;
    let answer_records = answers
        .validate_against(review_output)
        .map_err(|_| RevisionError::InvalidAnswers)?;
    let proposal_source = super::revision_proposal_source(request)?;
    let source_binding_bytes = request
        .outbound_bytes()
        .map_err(|_| RevisionError::InvalidRequest)?;
    let lens_bytes =
        serde_json::to_vec(&request.lens).map_err(|_| RevisionError::InvalidRequest)?;
    let review_bytes =
        serde_json::to_vec(review_output).map_err(|_| RevisionError::InvalidRequest)?;
    let answers_bytes =
        serde_json::to_vec(&answer_records).map_err(|_| RevisionError::InvalidRequest)?;
    let binding = super::revision_request_binding_from_bytes(
        request,
        &source_binding_bytes,
        &lens_bytes,
        &review_bytes,
        &answers_bytes,
    )?;
    let (proposal, question_coverage) = decode_revision_proposal(
        raw_response,
        request,
        review_output,
        answers,
        &proposal_source,
    )?;
    Ok(ValidatedRevisionCapture {
        proposal,
        question_coverage,
        binding,
    })
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RevisionCoverageWireStatus {
    Represented { change_ids: Vec<u32> },
    IntentionallyOmitted { reason: String },
    // An empty struct variant, not a unit variant: `deny_unknown_fields`
    // rejects an unexpected field only on a struct shape.
    NotAddressed {},
}

/// Decode through `Value` first so duplicate JSON member names keep the
/// previous last-member-wins behavior; the tagged derive owns every other
/// acceptance rule.
fn decode_coverage_status<'de, D>(deserializer: D) -> Result<RevisionCoverageWireStatus, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    if !value.is_object() {
        return Err(serde::de::Error::custom(
            "revision coverage status must be an object",
        ));
    }
    serde_json::from_value(value).map_err(serde::de::Error::custom)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionEditWire {
    range: ByteRange,
    expected_source: String,
    replacement: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionGroupWire {
    rationale: String,
    edits: Vec<RevisionEditWire>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionCoverageWire {
    question_index: usize,
    question_id: String,
    #[serde(deserialize_with = "decode_coverage_status")]
    status: RevisionCoverageWireStatus,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionOutputWire {
    schema_version: String,
    groups: Vec<RevisionGroupWire>,
    question_coverage: Vec<RevisionCoverageWire>,
}

pub(super) fn decode_revision_proposal(
    input: &str,
    request: &doc_review::ReviewRequest,
    review_output: &doc_review::ReviewModelOutput,
    answers: &RevisionAnswers,
    proposal_source: &str,
) -> Result<(RevisionProposal, Vec<RevisionQuestionCoverage>), RevisionError> {
    let wire: RevisionOutputWire =
        serde_json::from_str(input).map_err(|_| RevisionError::MalformedResponse)?;
    if wire.schema_version != REVISION_SCHEMA_VERSION {
        return Err(RevisionError::MalformedResponse);
    }
    let answer_records = answers
        .validate_against(review_output)
        .map_err(|_| RevisionError::InvalidAnswers)?;
    if wire.question_coverage.len() != answer_records.len() {
        return Err(RevisionError::MalformedResponse);
    }
    let mut seen = vec![false; answer_records.len()];
    let mut has_represented_question = false;
    let mut coverage_drafts = Vec::with_capacity(wire.question_coverage.len());
    for coverage in wire.question_coverage {
        let Some(answer) = answer_records.get(coverage.question_index) else {
            return Err(RevisionError::MalformedResponse);
        };
        if seen[coverage.question_index] {
            return Err(RevisionError::MalformedResponse);
        }
        seen[coverage.question_index] = true;
        if coverage.question_id != answer.question_id {
            return Err(RevisionError::MalformedResponse);
        }
        let valid_for_answer = match (&answer.state, &coverage.status) {
            (
                state,
                RevisionCoverageWireStatus::Represented { .. }
                | RevisionCoverageWireStatus::IntentionallyOmitted { .. },
            ) if state == "answered" => true,
            (
                state,
                RevisionCoverageWireStatus::IntentionallyOmitted { .. }
                | RevisionCoverageWireStatus::NotAddressed { .. },
            ) if state == "unanswered" || state == "intentionally_unspecified" => true,
            _ => false,
        };
        if !valid_for_answer {
            return Err(RevisionError::MalformedResponse);
        }
        if let RevisionCoverageWireStatus::IntentionallyOmitted { reason } = &coverage.status
            && (reason.trim().is_empty() || reason.len() > REVISION_MAX_ANSWER_BYTES)
        {
            return Err(RevisionError::MalformedResponse);
        }
        if matches!(
            &coverage.status,
            RevisionCoverageWireStatus::Represented { .. }
        ) {
            has_represented_question = true;
        }
        coverage_drafts.push((
            coverage.question_index,
            coverage.question_id,
            coverage.status,
        ));
    }
    if seen.iter().any(|covered| !covered) {
        return Err(RevisionError::MalformedResponse);
    }

    let selection_start = match request.scope {
        doc_review::ReviewScope::Selection { range, .. } => range.start,
        doc_review::ReviewScope::Document | doc_review::ReviewScope::AgentSkillPackage => 0,
    };
    let selection_limit = match request.scope {
        doc_review::ReviewScope::Selection { range, .. } => Some(range.len()),
        doc_review::ReviewScope::Document | doc_review::ReviewScope::AgentSkillPackage => None,
    };
    let mut changes = Vec::with_capacity(wire.groups.len());
    for group in wire.groups {
        let edits = group
            .edits
            .into_iter()
            .map(|edit| {
                if selection_limit.is_some_and(|limit| edit.range.end > limit) {
                    return Err(RevisionError::ProposalRejected);
                }
                let start = edit
                    .range
                    .start
                    .checked_add(selection_start)
                    .ok_or(RevisionError::ProposalRejected)?;
                let end = edit
                    .range
                    .end
                    .checked_add(selection_start)
                    .ok_or(RevisionError::ProposalRejected)?;
                let range =
                    ByteRange::new(start, end).map_err(|_| RevisionError::ProposalRejected)?;
                Ok(RevisionEdit::new(
                    range,
                    edit.expected_source,
                    edit.replacement,
                ))
            })
            .collect::<Result<Vec<_>, RevisionError>>()?;
        changes.push(RevisionChange::new(group.rationale, edits));
    }
    if changes.is_empty() && has_represented_question {
        return Err(RevisionError::MalformedResponse);
    }
    let proposal = RevisionProposal::validate(
        proposal_source,
        request.snapshot,
        changes,
        RevisionLimits::default(),
    )
    .map_err(|_| RevisionError::ProposalRejected)?;
    let local_change_ids = proposal
        .hunks()
        .iter()
        .map(|hunk| hunk.change_id())
        .collect::<Vec<_>>();
    let question_coverage = coverage_drafts
        .into_iter()
        .map(|(question_index, question_id, status)| {
            let status = match status {
                RevisionCoverageWireStatus::Represented { change_ids } => {
                    if change_ids.is_empty() {
                        return Err(RevisionError::MalformedResponse);
                    }
                    let mut local_ids = Vec::with_capacity(change_ids.len());
                    for raw_id in change_ids {
                        let change_id = ChangeId(raw_id);
                        if !local_change_ids.contains(&change_id) || local_ids.contains(&change_id)
                        {
                            return Err(RevisionError::MalformedResponse);
                        }
                        local_ids.push(change_id);
                    }
                    local_ids.sort_unstable();
                    RevisionQuestionCoverageStatus::Represented {
                        change_ids: local_ids,
                    }
                }
                RevisionCoverageWireStatus::IntentionallyOmitted { reason } => {
                    RevisionQuestionCoverageStatus::IntentionallyOmitted { reason }
                }
                RevisionCoverageWireStatus::NotAddressed {} => {
                    RevisionQuestionCoverageStatus::NotAddressed
                }
            };
            Ok(RevisionQuestionCoverage::new(
                question_id,
                question_index,
                status,
            ))
        })
        .collect::<Result<Vec<_>, RevisionError>>()?;
    Ok((proposal, question_coverage))
}
