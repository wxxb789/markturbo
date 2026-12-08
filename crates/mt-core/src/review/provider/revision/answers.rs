//! Revision answer states, stable question identity, and coverage evidence.

use std::fmt;

use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::review as doc_review;
use crate::review::revision::ChangeId;

use super::super::REVISION_MAX_ANSWER_BYTES;

/// One explicit state for a clarification answer. Answer text is inert data:
/// it is never parsed as Markdown, a command, a URL, or a provider instruction.
#[derive(Clone, PartialEq, Eq)]
pub enum RevisionAnswer {
    Unanswered,
    IntentionallyUnspecified,
    Answered(String),
}

impl RevisionAnswer {
    /// The stable serialized label for this answer state.
    pub fn state_label(&self) -> &'static str {
        match self {
            Self::Unanswered => "unanswered",
            Self::IntentionallyUnspecified => "intentionally_unspecified",
            Self::Answered(_) => "answered",
        }
    }

    pub const fn unanswered() -> Self {
        Self::Unanswered
    }

    pub const fn intentionally_unspecified() -> Self {
        Self::IntentionallyUnspecified
    }

    pub fn answered(answer: impl Into<String>) -> Self {
        Self::Answered(answer.into())
    }

    fn as_redacted_debug(&self) -> &'static str {
        match self {
            Self::Answered(_) => "<redacted>",
            Self::Unanswered | Self::IntentionallyUnspecified => "<none>",
        }
    }
}

impl fmt::Debug for RevisionAnswer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RevisionAnswer")
            .field("state", &self.state_label())
            .field("answer", &self.as_redacted_debug())
            .finish()
    }
}

/// Answers bound to the exact ordered question list from one validated Review.
#[derive(Clone, PartialEq, Eq)]
pub struct RevisionAnswers {
    answers: Vec<RevisionAnswer>,
}

#[derive(Debug, Clone, Serialize)]
pub(super) struct RevisionAnswerRecord {
    question_index: usize,
    pub(super) question_id: String,
    pub(super) state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<String>,
}

/// Return the stable identifier bound to one frozen clarification question.
pub fn revision_question_id(
    question_index: usize,
    question: &doc_review::ClarificationQuestion,
) -> String {
    let mut digest = Sha256::new();
    digest.update(b"markturbo-revision-question-v1\0");
    digest.update((question_index as u64).to_be_bytes());
    digest.update(question.question.as_str().as_bytes());
    digest.update([match question.priority {
        doc_review::ClarificationPriority::Critical => 0,
        doc_review::ClarificationPriority::High => 1,
        doc_review::ClarificationPriority::Medium => 2,
        doc_review::ClarificationPriority::Low => 3,
    }]);
    if let Some(impact) = &question.impact {
        digest.update([1]);
        digest.update(impact.as_str().as_bytes());
    } else {
        digest.update([0]);
    }
    crate::hex::encode(&digest.finalize())
}

pub(super) fn revision_answer_records(
    review_output: &doc_review::ReviewModelOutput,
    answers: &[RevisionAnswer],
) -> Vec<RevisionAnswerRecord> {
    review_output
        .clarification_questions
        .iter()
        .enumerate()
        .zip(answers)
        .map(
            |((question_index, question), answer)| RevisionAnswerRecord {
                question_index,
                question_id: revision_question_id(question_index, question),
                state: answer.state_label().to_owned(),
                answer: match answer {
                    RevisionAnswer::Answered(value) => Some(value.clone()),
                    RevisionAnswer::Unanswered | RevisionAnswer::IntentionallyUnspecified => None,
                },
            },
        )
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevisionAnswerError {
    TooManyAnswers,
    EmptyAnswer,
    AnswerTooLarge,
    QuestionCountMismatch { expected: usize, actual: usize },
}

impl RevisionAnswers {
    pub fn new(answers: Vec<RevisionAnswer>) -> Result<Self, RevisionAnswerError> {
        let answers = Self::for_recovery(answers)?;
        answers.validate_values()?;
        Ok(answers)
    }

    /// Rebuild stored answer states without applying submission-time value validation.
    ///
    /// Recovery preserves unanswered and intentionally-unspecified drafts;
    /// answer values are validated when a Revision request is prepared.
    pub fn for_recovery(answers: Vec<RevisionAnswer>) -> Result<Self, RevisionAnswerError> {
        if answers.len() > doc_review::MAX_CLARIFICATION_QUESTIONS {
            return Err(RevisionAnswerError::TooManyAnswers);
        }
        Ok(Self { answers })
    }

    fn validate_values(&self) -> Result<(), RevisionAnswerError> {
        for answer in &self.answers {
            if let RevisionAnswer::Answered(value) = answer {
                if value.trim().is_empty() {
                    return Err(RevisionAnswerError::EmptyAnswer);
                }
                if value.len() > REVISION_MAX_ANSWER_BYTES {
                    return Err(RevisionAnswerError::AnswerTooLarge);
                }
            }
        }
        Ok(())
    }

    pub fn empty() -> Self {
        Self {
            answers: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.answers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.answers.is_empty()
    }

    pub fn as_slice(&self) -> &[RevisionAnswer] {
        &self.answers
    }

    pub(super) fn validate_against(
        &self,
        review_output: &doc_review::ReviewModelOutput,
    ) -> Result<Vec<RevisionAnswerRecord>, RevisionAnswerError> {
        self.validate_values()?;
        let expected = review_output.clarification_questions.len();
        if self.answers.len() != expected {
            return Err(RevisionAnswerError::QuestionCountMismatch {
                expected,
                actual: self.answers.len(),
            });
        }
        Ok(revision_answer_records(review_output, &self.answers))
    }
}

impl fmt::Debug for RevisionAnswers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RevisionAnswers")
            .field("count", &self.answers.len())
            .field("answers", &"<redacted>")
            .finish()
    }
}

impl fmt::Display for RevisionAnswerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooManyAnswers => formatter.write_str("Revision contains too many answers"),
            Self::EmptyAnswer => formatter.write_str("Revision answer text cannot be empty"),
            Self::AnswerTooLarge => formatter.write_str("Revision answer text is too large"),
            Self::QuestionCountMismatch { expected, actual } => write!(
                formatter,
                "Revision answer count {actual} does not match the {expected} Review questions"
            ),
        }
    }
}

impl std::error::Error for RevisionAnswerError {}

/// The disposition of one validated Review question in a Revision result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RevisionQuestionCoverageStatus {
    Represented { change_ids: Vec<ChangeId> },
    IntentionallyOmitted { reason: String },
    NotAddressed,
}

/// Read-only, UI-facing coverage evidence for one frozen clarification question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionQuestionCoverage {
    question_id: String,
    question_index: usize,
    status: RevisionQuestionCoverageStatus,
}

impl RevisionQuestionCoverage {
    pub(super) fn new(
        question_id: String,
        question_index: usize,
        status: RevisionQuestionCoverageStatus,
    ) -> Self {
        Self {
            question_id,
            question_index,
            status,
        }
    }

    pub fn question_id(&self) -> &str {
        &self.question_id
    }

    pub const fn question_index(&self) -> usize {
        self.question_index
    }

    pub fn status(&self) -> &RevisionQuestionCoverageStatus {
        &self.status
    }
}
