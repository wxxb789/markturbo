//! Per-tab Revision session models, screen swapping, context binding, status
//! projection, edit tracking, and field visibility.

use super::super::*;
use super::RevisionDecisions;

/// One clarification answer bound to a signal the panel edits.
#[derive(Clone, PartialEq)]
pub struct RevisionQuestionView {
    pub ordinal: usize,
    pub question: String,
    pub priority: String,
    pub answer: Signal<String>,
}

/// One proposed edit (or group of edits sharing a change id) for diff review.
#[derive(Clone, PartialEq)]
pub struct RevisionHunkView {
    pub ordinal: usize,
    pub change_id: u32,
    pub rationale: String,
    pub before: String,
    pub after: String,
    pub accepted: Signal<bool>,
}

/// Immutable inputs retained after a successful Review for a later Revision.
#[derive(Clone)]
pub(crate) struct RevisionContext {
    pub(super) tab_id: u64,
    /// The tab's source revision the Review read: once the text moves on,
    /// the Review no longer describes it and no Revision is prepared from it.
    pub(super) revision: u64,
    pub(super) request: ReviewRequest,
    pub(super) output: ReviewModelOutput,
    pub(super) language: ReviewLanguage,
}

/// One tab's Revision session: what its Review produced and everything that
/// followed — the frozen output, the answers, the live proposal and its
/// status, and the decision stack with the reading position. The shown
/// signals are the active tab's copy; a tab switch swaps it, and a background
/// tab's answer writes the store without touching what is on screen.
#[derive(Clone, Default)]
pub(crate) struct RevisionSession {
    pub(crate) context: Option<RevisionContext>,
    pub(crate) ledger: Option<RevisionLedger>,
    pub(crate) decisions: RevisionDecisions,
    pub(crate) not_applied: usize,
    pub(crate) questions: Vec<RevisionQuestionView>,
    pub(crate) hunks: Vec<RevisionHunkView>,
    pub(crate) status: Option<SharedString>,
    pub(crate) status_error: bool,
}

impl RevisionSession {
    /// Whether every part of the session is its default.
    pub(in super::super) fn is_empty(&self) -> bool {
        self.context.is_none()
            && self.ledger.is_none()
            && self.decisions == RevisionDecisions::default()
            && self.questions.is_empty()
            && self.hunks.is_empty()
            && self.status.is_none()
            && self.not_applied == 0
    }
}

impl AppState {
    /// The one Revision request in flight, as the slot the request lifecycle
    /// drives.
    pub(in super::super) fn revision_request_slot(&self) -> &RequestSlot<u64> {
        &self.revision_request
    }

    /// The Revision state the shown signals hold now, as a session.
    pub(in super::super) fn shown_revision_session(&self) -> RevisionSession {
        RevisionSession {
            context: self.revision_context.borrow().clone(),
            ledger: self.revision_ledger.borrow().clone(),
            decisions: self.revision_decisions.get_untracked(),
            not_applied: self.revision_not_applied.get_untracked(),
            questions: self.revision_questions.get_untracked(),
            hunks: self.revision_hunks.get_untracked(),
            status: self.revision_status.get_untracked(),
            status_error: self.revision_status_error.get_untracked(),
        }
    }

    /// Put `session` on screen: the signals the Revision field reads.
    pub(in super::super) fn show_revision_session(&self, session: &RevisionSession) {
        *self.revision_context.borrow_mut() = session.context.clone();
        *self.revision_ledger.borrow_mut() = session.ledger.clone();
        self.revision_decisions.set(session.decisions.clone());
        self.revision_not_applied.set(session.not_applied);
        self.revision_questions.set(session.questions.clone());
        self.revision_hunks.set(session.hunks.clone());
        self.revision_status.set(session.status.clone());
        self.revision_status_error.set(session.status_error);
    }

    /// Write `tab_id`'s Revision session. Shown only while that tab is
    /// active, so a background tab's answer never replaces the screen's.
    pub(in super::super) fn write_revision_session(&self, tab_id: u64, revision: RevisionSession) {
        if self.active_id_untracked() == Some(tab_id) {
            self.update_tab_session(tab_id, |session| session.revision = revision.clone());
            self.show_revision_session(&revision);
        } else {
            self.update_tab_session(tab_id, |session| session.revision = revision);
        }
    }

    /// Save the shown Revision state under the tab it belongs to.
    pub(in super::super) fn store_shown_revision_session(&self, tab_id: u64) {
        let revision = self.shown_revision_session();
        self.update_tab_session(tab_id, |session| session.revision = revision);
    }

    /// Load `tab_id`'s Revision session onto the screen; an unknown tab shows
    /// nothing of the previous tab's.
    pub(in super::super) fn load_revision_session(&self, tab_id: u64) {
        let revision = self.tab_session(tab_id).revision;
        self.show_revision_session(&revision);
    }

    pub(in super::super) fn set_revision_context(
        &self,
        origin: ReviewOrigin,
        request: ReviewRequest,
        output: ReviewModelOutput,
        language: ReviewLanguage,
    ) {
        let questions = output
            .clarification_questions
            .iter()
            .enumerate()
            .map(|(ordinal, question)| RevisionQuestionView {
                ordinal,
                question: question.question.as_str().to_owned(),
                priority: format!("{:?}", question.priority),
                answer: signal(String::new()),
            })
            .collect();
        self.write_revision_session(
            origin.tab_id,
            RevisionSession {
                context: Some(RevisionContext {
                    tab_id: origin.tab_id,
                    revision: origin.snapshot.revision,
                    request,
                    output,
                    language,
                }),
                questions,
                ..RevisionSession::default()
            },
        );
        self.cancel_revision_owned_by(origin.tab_id);
    }

    pub(in super::super) fn reset_revision(&self) {
        let Some(tab_id) = self
            .revision_context
            .borrow()
            .as_ref()
            .map(|context| context.tab_id)
            .or_else(|| self.active_id_untracked())
        else {
            return;
        };
        self.reset_revision_for(tab_id);
    }

    /// Clear `tab_id`'s Revision session; the shown signals only when that tab
    /// is the one on screen.
    pub(in super::super) fn reset_revision_for(&self, tab_id: u64) {
        self.update_tab_session(tab_id, |session| {
            session.revision = RevisionSession::default();
        });
        if self.active_id_untracked() == Some(tab_id) {
            self.show_revision_session(&RevisionSession::default());
        }
        self.cancel_revision_owned_by(tab_id);
    }

    pub(super) fn set_revision_status(&self, message: impl Into<SharedString>, error: bool) {
        self.revision_status_error.set(error);
        self.revision_status.set(Some(message.into()));
        if let Some(tab_id) = self.active_id_untracked() {
            self.store_shown_revision_session(tab_id);
        }
    }

    /// Set `tab_id`'s Revision status; shown only when that tab is the one on
    /// screen, so a background tab's failure does not speak for this tab.
    pub(super) fn set_revision_status_for(
        &self,
        tab_id: u64,
        message: impl Into<SharedString>,
        error: bool,
    ) {
        let mut session = self.tab_session(tab_id).revision;
        session.status = Some(message.into());
        session.status_error = error;
        self.write_revision_session(tab_id, session);
    }

    /// Follow an edit of tab `id` with the live proposal's ledger, so each
    /// hunk the edit did not touch keeps its place. The tab on screen uses the
    /// shown ledger; a background tab's session keeps its own.
    pub(in super::super) fn observe_revision_edit(&self, id: u64) {
        let edit = |ledger: &mut RevisionLedger| {
            if ledger.tab_id() != id {
                return;
            }
            if let Some(tab) = self.tab(id) {
                tab.text.with(|text| ledger.observe(text));
            }
        };
        if self.active_id_untracked() == Some(id) {
            let mut slot = self.revision_ledger.borrow_mut();
            if let Some(ledger) = slot.as_mut() {
                edit(ledger);
            }
            return;
        }
        self.update_tab_session(id, |session| {
            if let Some(ledger) = session.revision.ledger.as_mut() {
                edit(ledger);
            }
        });
    }

    /// Whether the Revision field is showing anything: a request in flight,
    /// a proposal, or an outcome line.
    pub fn revision_field_open(&self) -> bool {
        self.revision_busy()
            || self.revision_hunks.with(|hunks| !hunks.is_empty())
            || self.revision_status.get().is_some()
    }

    /// [`Self::revision_field_open`] for the shown hunk and status signals,
    /// without subscribing to either.
    pub(in super::super) fn revision_field_open_untracked(&self) -> bool {
        !self.revision_hunks.with_untracked(|hunks| hunks.is_empty())
            || self.revision_status.get_untracked().is_some()
    }

    /// Whether the live proposal belongs to a tab other than the one on
    /// screen: its hunks are placed in that tab's text, so nothing can be
    /// decided into this one. An edit to the proposal's own tab does not
    /// make the whole proposal stale — each hunk the edit touched says so on
    /// its own ([`revision_hunk_part_changed`](Self::revision_hunk_part_changed)).
    pub fn revision_is_stale(&self) -> bool {
        let ledger = self.revision_ledger.borrow();
        ledger
            .as_ref()
            .is_some_and(|ledger| self.active_id() != Some(ledger.tab_id()))
    }
}
