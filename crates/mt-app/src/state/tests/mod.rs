use std::sync::Arc;

use mt_core::{
    credentials::{CredentialError, Secret, SecureCredentialStore},
    review::{
        ByteRange,
        revision::{RevisionChange, RevisionEdit, RevisionLimits},
    },
};

use super::*;

/// A credential store with nothing in it: the test never reaches the
/// platform's secure store.
struct NoStore;

impl SecureCredentialStore for NoStore {
    fn is_supported(&self) -> bool {
        false
    }
    fn read(&self, _: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(None)
    }
    fn write(&self, _: &str, _: &Secret) -> Result<(), CredentialError> {
        Ok(())
    }
    fn delete(&self, _: &str) -> Result<(), CredentialError> {
        Ok(())
    }
}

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

#[derive(Default)]
struct FailingDeleteStore {
    values: std::sync::Mutex<std::collections::HashMap<String, Secret>>,
    fail_delete: std::sync::atomic::AtomicBool,
}

impl SecureCredentialStore for FailingDeleteStore {
    fn is_supported(&self) -> bool {
        true
    }
    fn read(&self, target: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(self
            .values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(target)
            .cloned())
    }
    fn read_versioned(
        &self,
        target: &str,
    ) -> Result<Option<(Secret, Option<u64>)>, CredentialError> {
        Ok(self.read(target)?.map(|secret| (secret, Some(1))))
    }
    fn write(&self, target: &str, secret: &Secret) -> Result<(), CredentialError> {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(target.to_owned(), secret.clone());
        Ok(())
    }
    fn delete(&self, target: &str) -> Result<(), CredentialError> {
        if self.fail_delete.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Secret::new("").expect_err("an empty secret is refused"));
        }
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(target);
        Ok(())
    }
}

fn configure_endpoint(state: &AppState) {
    state.settings.update(|settings| {
        settings.model_provider = "openai-chat".to_owned();
        settings.model_base_url = "http://127.0.0.1:11434/v1".to_owned();
    });
}

mod copy;
mod focus;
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
