//! Pure Review presentation models and projection from `mt_core::review`
//! results and errors into localized strings and anchored UI items.

use super::super::{
    ClarificationPriority, FindingKind, Language, ModelCallError, ReviewError, ReviewResult,
    ReviewStatus, SourceAnchor, SourceLocation,
};

/// A Review result reduced to the strings the panel shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReviewView {
    pub status: String,
    pub diagnostic: Option<String>,
    pub sections: Vec<ReviewSection>,
    pub findings: Vec<String>,
    pub questions: Vec<String>,
    /// Whether the source moved on after this result: the field says so, and
    /// the column keeps only the afterimage.
    pub stale: bool,
    /// The findings with their anchors intact: the field writes their line
    /// ranges and the column lights the anchored words.
    pub findings_anchored: Vec<ReviewFindingView>,
    /// The questions with priority and impact kept apart: the field orders
    /// them and shows one at a time.
    pub questions_detail: Vec<ReviewQuestionView>,
    /// The tab this result belongs to; the column lights findings only in
    /// that tab's text.
    pub tab_id: Option<u64>,
    /// Why the review failed, when it did: the field writes the plain
    /// diagnostic line the spec asks for.
    pub failure: Option<ReviewFailure>,
    /// Whether the reviewed Agent Skill package omitted a normally in-scope
    /// supporting file: the result is labelled partial, never complete.
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReviewSection {
    pub title: String,
    pub items: Vec<String>,
}

/// One grounded finding as the review field and the document's light need it.
///
/// `stated` decides where the light is: a stated finding makes the anchored
/// glyphs themselves emit, an inferred one makes the air beside them. The
/// location is the model's anchor as the core resolved it, so neither surface
/// can invent a source position.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewFindingView {
    pub stated: bool,
    pub text: String,
    pub location: Option<SourceLocation>,
}

/// One clarification question with its priority and impact kept apart.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewQuestionView {
    pub priority: ClarificationPriority,
    pub question: String,
    pub impact: Option<String>,
}

/// Why Review could not be prepared, so nothing left the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewUnavailable {
    /// No model provider or credential is configured.
    NotSetUp,
    /// The document or its context cannot form a review request.
    Unpreparable,
}

/// Why a sent Review produced no result, as the field's copy names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewFailure {
    /// The provider did not answer in time.
    Timeout,
    /// The answer could not be read as a review.
    Malformed,
    /// The wait was cancelled; nothing changed.
    Cancelled,
    /// Anything else, shown with the localized status and the detail.
    Other,
}

impl ReviewView {
    /// Whether `self` and `other` are the same result: the same understood
    /// sections, findings and questions. The status text and the stale flag
    /// change under one result without it becoming a new arrival.
    pub fn same_result(&self, other: &Self) -> bool {
        self.sections == other.sections
            && self.findings_anchored == other.findings_anchored
            && self.questions_detail == other.questions_detail
    }

    pub(super) fn from_result(result: &ReviewResult, stale: bool, language: Language) -> Self {
        let mut view = Self {
            status: crate::i18n::t(
                language,
                if stale {
                    crate::i18n::Key::ReviewStale
                } else {
                    match result.status {
                        ReviewStatus::Ready => crate::i18n::Key::ReviewReady,
                        ReviewStatus::Stale => crate::i18n::Key::ReviewStale,
                        ReviewStatus::Diagnostic => crate::i18n::Key::ReviewMalformed,
                    }
                },
            )
            .to_owned(),
            diagnostic: result
                .diagnostic
                .as_ref()
                .map(|diagnostic| diagnostic.message.as_str().to_owned()),
            stale: stale || matches!(result.status, ReviewStatus::Stale),
            ..Self::default()
        };
        let Some(output) = &result.output else {
            return view;
        };
        view.sections = sections(&output.understood_intent, language);
        view.findings = output
            .findings
            .iter()
            .map(|finding| {
                let kind = match finding.kind {
                    FindingKind::Source | FindingKind::SourceStatement => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewSourceStatement)
                    }
                    FindingKind::Inference => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewInference)
                    }
                };
                format!("{kind}: {}", finding.text.as_str())
            })
            .collect();
        view.findings_anchored = output
            .findings
            .iter()
            .map(|finding| ReviewFindingView {
                stated: matches!(
                    finding.kind,
                    FindingKind::Source | FindingKind::SourceStatement
                ),
                text: finding.text.as_str().to_owned(),
                location: match &finding.anchor {
                    SourceAnchor::Document { location } => Some(*location),
                    _ => None,
                },
            })
            .collect();
        view.questions = output
            .clarification_questions
            .iter()
            .map(|question| {
                let priority = match question.priority {
                    ClarificationPriority::Critical => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityCritical)
                    }
                    ClarificationPriority::High => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityHigh)
                    }
                    ClarificationPriority::Medium => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityMedium)
                    }
                    ClarificationPriority::Low => {
                        crate::i18n::t(language, crate::i18n::Key::ReviewPriorityLow)
                    }
                };
                match &question.impact {
                    Some(impact) => format!(
                        "[{priority}] {}\n{}",
                        question.question.as_str(),
                        impact.as_str()
                    ),
                    None => format!("[{priority}] {}", question.question.as_str()),
                }
            })
            .collect();
        view.questions_detail = output
            .clarification_questions
            .iter()
            .map(|question| ReviewQuestionView {
                priority: question.priority,
                question: question.question.as_str().to_owned(),
                impact: question
                    .impact
                    .as_ref()
                    .map(|impact| impact.as_str().to_owned()),
            })
            .collect();
        view
    }

    pub(super) fn from_error(error: &ReviewError, language: Language) -> Self {
        Self {
            status: crate::i18n::t(language, crate::i18n::Key::ReviewFailed).to_owned(),
            diagnostic: Some(error.to_string()),
            failure: Some(match error {
                ReviewError::Call {
                    error: ModelCallError::Timeout,
                    ..
                } => ReviewFailure::Timeout,
                ReviewError::MalformedResponse { .. }
                | ReviewError::Call {
                    error:
                        ModelCallError::MissingResponseText | ModelCallError::ResponseTooLarge { .. },
                    ..
                } => ReviewFailure::Malformed,
                ReviewError::Call {
                    error: ModelCallError::Cancelled,
                    ..
                } => ReviewFailure::Cancelled,
                _ => ReviewFailure::Other,
            }),
            ..Self::default()
        }
    }
}

fn sections(intent: &mt_core::review::ReviewSections, language: Language) -> Vec<ReviewSection> {
    let list = |title: crate::i18n::Key, items: &[mt_core::review::StructuredText]| ReviewSection {
        title: crate::i18n::t(language, title).to_owned(),
        items: items.iter().map(|item| item.as_str().to_owned()).collect(),
    };
    [
        ReviewSection {
            title: crate::i18n::t(language, crate::i18n::Key::ReviewStatedGoal).to_owned(),
            items: vec![intent.stated_goal.as_str().to_owned()],
        },
        list(crate::i18n::Key::ReviewContext, &intent.relevant_context),
        list(crate::i18n::Key::ReviewConstraints, &intent.constraints),
        list(crate::i18n::Key::ReviewNonGoals, &intent.non_goals),
        ReviewSection {
            title: crate::i18n::t(language, crate::i18n::Key::ReviewDeliverable).to_owned(),
            items: vec![intent.expected_deliverable.as_str().to_owned()],
        },
        list(
            crate::i18n::Key::ReviewSuccessEvidence,
            &intent.success_evidence,
        ),
        list(
            crate::i18n::Key::ReviewAssumptions,
            &intent.inferred_assumptions,
        ),
        list(
            crate::i18n::Key::ReviewDecisions,
            &intent.unresolved_decisions,
        ),
    ]
    .into_iter()
    .filter(|section| !section.items.is_empty())
    .collect()
}
