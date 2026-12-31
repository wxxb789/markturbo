//! Destructive document lifecycle state machine, independent of GUI concerns.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DOCUMENT_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocumentId(u64);

impl DocumentId {
    pub fn next() -> Self {
        Self(NEXT_DOCUMENT_ID.fetch_add(1, Ordering::Relaxed))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BufferSnapshot {
    revision: u64,
    text: String,
}

impl BufferSnapshot {
    pub fn new(revision: u64, text: String) -> Self {
        Self { revision, text }
    }

    pub fn matches(&self, revision: u64, text: &str) -> bool {
        self.revision == revision && self.text == text
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentLifecycle {
    pub id: DocumentId,
    pub dirty: bool,
    /// The exact buffer state that a destructive decision would dispose of.
    /// A document can become dirty again while another document's prompt is
    /// open, so dirty alone is not permission to proceed.
    pub snapshot: BufferSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestructiveAction {
    CloseTab(DocumentId),
    CloseWindow,
    ReplaceWorkspace(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirtyDecision {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DestructiveResolution {
    Prompt(DocumentId),
    Proceed(DestructiveAction),
    Cancelled,
    SaveFailed(DocumentId),
}

#[derive(Debug, Clone)]
pub struct DestructiveRequest {
    action: DestructiveAction,
    prompted: Option<PromptedDocument>,
    handled: HashMap<DocumentId, BufferSnapshot>,
}

#[derive(Debug, Clone)]
struct PromptedDocument {
    id: DocumentId,
    snapshot: BufferSnapshot,
}

impl DestructiveRequest {
    pub fn new(action: DestructiveAction, documents: &[DocumentLifecycle]) -> Self {
        let mut request = Self {
            action,
            prompted: None,
            handled: HashMap::new(),
        };
        request.revalidate(documents);
        request
    }

    pub fn current(&self) -> Option<DocumentId> {
        self.prompted.as_ref().map(|document| document.id)
    }

    pub fn initial_resolution(&self) -> DestructiveResolution {
        match self.current() {
            Some(id) => DestructiveResolution::Prompt(id),
            None => DestructiveResolution::Proceed(self.action.clone()),
        }
    }

    /// Re-scan every document that this action could destroy. A matching
    /// handled snapshot remains authorized; a new revision needs its own
    /// explicit decision.
    pub fn revalidate(&mut self, documents: &[DocumentLifecycle]) -> DestructiveResolution {
        let mut next_prompt = None;
        for document in self.relevant_documents(documents) {
            let handled = self
                .handled
                .get(&document.id)
                .is_some_and(|handled| handled == &document.snapshot);
            if document.dirty && !handled {
                next_prompt = Some(PromptedDocument {
                    id: document.id,
                    snapshot: document.snapshot.clone(),
                });
                break;
            }
        }
        self.prompted = next_prompt;
        self.initial_resolution()
    }

    /// A modal answer is permission only for the exact dirty snapshot that
    /// caused the modal. The caller checks this before invoking a Save or
    /// recording a Discard.
    pub fn current_prompt_matches(&self, documents: &[DocumentLifecycle]) -> bool {
        let Some(prompted) = self.prompted.as_ref() else {
            return false;
        };
        self.relevant_documents(documents).any(|document| {
            document.id == prompted.id && document.dirty && document.snapshot == prompted.snapshot
        })
    }

    pub fn decide(
        &mut self,
        decision: DirtyDecision,
        saved_snapshot: Option<BufferSnapshot>,
        documents: &[DocumentLifecycle],
    ) -> DestructiveResolution {
        let Some(prompted) = self.prompted.clone() else {
            return self.revalidate(documents);
        };

        match decision {
            DirtyDecision::Cancel => DestructiveResolution::Cancelled,
            DirtyDecision::Save if saved_snapshot.as_ref() != Some(&prompted.snapshot) => {
                DestructiveResolution::SaveFailed(prompted.id)
            }
            DirtyDecision::Save => {
                // A successful save makes the document clean, so it no longer
                // matches `current_prompt_matches`. The caller supplies the
                // snapshot it actually wrote as the durable authorization.
                self.handled.insert(prompted.id, prompted.snapshot);
                self.revalidate(documents)
            }
            DirtyDecision::Discard => {
                // A result from an old prompt cannot authorize discarding text
                // that arrived while the prompt was open.
                if !self.current_prompt_matches(documents) {
                    return self.revalidate(documents);
                }
                self.handled.insert(prompted.id, prompted.snapshot);
                self.revalidate(documents)
            }
        }
    }

    fn relevant_documents<'a>(
        &'a self,
        documents: &'a [DocumentLifecycle],
    ) -> impl Iterator<Item = &'a DocumentLifecycle> + 'a {
        documents.iter().filter(move |document| match &self.action {
            DestructiveAction::CloseTab(id) => document.id == *id,
            DestructiveAction::CloseWindow | DestructiveAction::ReplaceWorkspace(_) => true,
        })
    }
}
