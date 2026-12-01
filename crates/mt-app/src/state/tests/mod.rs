use std::sync::Arc;

use mt_core::{
    credentials::{CredentialError, Secret, SecureCredentialStore},
    review::{
        ByteRange,
        revision::{RevisionChange, RevisionEdit, RevisionLimits},
    },
};

use super::*;
pub(crate) use crate::test_vault::NoStore;

const SOURCE: &str = "compiles but no check\n";

fn read_text(tab: &Tab) -> String {
    tab.text.get().to_string()
}

/// A Review output with one clarification question, for the Revision
/// probes.
fn revision_output(goal: &str, question: &str) -> ReviewModelOutput {
    ReviewModelOutput {
        schema_version: mt_core::review::REVIEW_SCHEMA_VERSION.to_owned(),
        scope: ReviewScope::Document,
        understood_intent: mt_core::review::ReviewSections {
            stated_goal: goal.into(),
            relevant_context: Vec::new(),
            constraints: Vec::new(),
            non_goals: Vec::new(),
            expected_deliverable: "a plan".into(),
            success_evidence: Vec::new(),
            inferred_assumptions: Vec::new(),
            unresolved_decisions: Vec::new(),
        },
        findings: Vec::new(),
        clarification_questions: vec![mt_core::review::ClarificationQuestion {
            priority: ClarificationPriority::High,
            question: question.into(),
            impact: None,
        }],
    }
}

#[derive(Default)]
struct FailingWriteStore;

impl SecureCredentialStore for FailingWriteStore {
    fn is_supported(&self) -> bool {
        true
    }
    fn read(&self, _: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(None)
    }
    fn write(&self, _: &str, _: &Secret) -> Result<(), CredentialError> {
        Err(Secret::new("").expect_err("an empty secret is refused"))
    }
    fn delete(&self, _: &str) -> Result<(), CredentialError> {
        Ok(())
    }
}

struct FailingReadStore;

impl SecureCredentialStore for FailingReadStore {
    fn is_supported(&self) -> bool {
        true
    }
    fn read(&self, _: &str) -> Result<Option<Secret>, CredentialError> {
        Err(Secret::new("").expect_err("an empty secret is refused"))
    }
    fn write(&self, _: &str, _: &Secret) -> Result<(), CredentialError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), CredentialError> {
        Ok(())
    }
}

pub(crate) fn state_with_test_vault() -> AppState {
    let store = Arc::new(NoStore);
    AppState::with_vault(CredentialVault::with_test_store(store))
}

fn configure_endpoint(state: &AppState) {
    state.settings.update(|settings| {
        settings.model_provider = "openai-chat".to_owned();
        settings.model_base_url = "http://127.0.0.1:11434/v1".to_owned();
    });
}

mod copy;
mod focus;
mod guard;
mod layer;
mod manifest;
mod notices;
mod request;
mod review;
mod revision;
mod selection;
mod settings;
mod tabs;
mod translation;
mod workspace;
