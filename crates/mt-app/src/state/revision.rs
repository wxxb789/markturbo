//! The Revision session: preparing from a Review, the hunk decision stack,
//! applying edits and the per-tab presentation.

use super::*;

use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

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
    tab_id: u64,
    /// The tab's source revision the Review read: once the text moves on,
    /// the Review no longer describes it and no Revision is prepared from it.
    revision: u64,
    request: ReviewRequest,
    output: ReviewModelOutput,
    language: ReviewLanguage,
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
    pub(super) fn is_empty(&self) -> bool {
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
    pub(super) fn revision_request_slot(&self) -> &RequestSlot<u64> {
        &self.revision_request
    }

    /// The Revision state the shown signals hold now, as a session.
    pub(super) fn shown_revision_session(&self) -> RevisionSession {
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
    pub(super) fn show_revision_session(&self, session: &RevisionSession) {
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
    pub(super) fn write_revision_session(&self, tab_id: u64, revision: RevisionSession) {
        self.update_tab_session(tab_id, |session| session.revision = revision.clone());
        if self.active_id_untracked() == Some(tab_id) {
            self.show_revision_session(&revision);
        }
    }

    /// Save the shown Revision state under the tab it belongs to.
    pub(super) fn store_shown_revision_session(&self, tab_id: u64) {
        let revision = self.shown_revision_session();
        self.update_tab_session(tab_id, |session| session.revision = revision);
    }

    /// Load `tab_id`'s Revision session onto the screen; an unknown tab shows
    /// nothing of the previous tab's.
    pub(super) fn load_revision_session(&self, tab_id: u64) {
        let revision = self.tab_session(tab_id).revision;
        self.show_revision_session(&revision);
    }

    pub(super) fn set_revision_context(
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
        self.cancel_revision_for(origin.tab_id);
    }

    pub(super) fn reset_revision(&self) {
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
    pub(super) fn reset_revision_for(&self, tab_id: u64) {
        self.update_tab_session(tab_id, |session| {
            session.revision = RevisionSession::default();
        });
        if self.active_id_untracked() == Some(tab_id) {
            self.show_revision_session(&RevisionSession::default());
        }
        self.cancel_revision_for(tab_id);
    }

    /// Build a Revision request from the frozen Review output and the answer
    /// states shown in the panel, then disclose it before any send. Nothing
    /// happens once the text changed since the Review: the Review describes
    /// text that is gone, and Review again is the only next step.
    pub fn start_revision(&self) {
        if self.revision_request.in_flight() {
            if self.revision_busy_elsewhere() {
                self.notify_at(
                    StatusSurface::Review,
                    StatusKind::Info,
                    flow_copy::S::RevisionWaitingElsewhere.text(self.settings.get().language),
                );
            }
            return;
        }
        let context = self.revision_context.borrow().as_ref().map(|context| {
            (
                context.tab_id,
                context.revision,
                context.request.clone(),
                context.output.clone(),
                context.language,
            )
        });
        let Some((tab_id, reviewed, request, output, language)) = context else {
            self.set_revision_status(
                flow_copy::S::RevisionUnavailable.text(self.settings.get().language),
                true,
            );
            return;
        };
        let current = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == tab_id)
            .map(|tab| tab.revision.get());
        if current != Some(reviewed) {
            return;
        }
        self.revision_not_applied.set(0);
        let answers: Vec<RevisionAnswer> = self
            .revision_questions
            .get()
            .iter()
            .map(|question| {
                let answer = question.answer.get();
                if answer.trim().is_empty() {
                    RevisionAnswer::Unanswered
                } else {
                    RevisionAnswer::Answered(answer)
                }
            })
            .collect();
        let answers = match RevisionAnswers::new(answers) {
            Ok(answers) => answers,
            Err(error) => {
                self.set_revision_status(
                    flow_copy::failed(
                        flow_copy::S::RevisionAnswersRejected,
                        self.settings.get().language,
                        &error,
                    ),
                    true,
                );
                return;
            }
        };
        let settings = self.settings_snapshot();
        let prepared = match PreparedReview::from_settings(&settings, self.credential_vault()) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.set_revision_status(flow_copy::revision_unavailable(settings.language), true);
                return;
            }
        };
        let bound = match prepared.bind_revision_request(request, output, answers, language) {
            Ok(bound) => bound,
            Err(error) => {
                self.set_revision_status(
                    flow_copy::failed(
                        flow_copy::S::RevisionRequestRejected,
                        settings.language,
                        &error,
                    ),
                    true,
                );
                return;
            }
        };
        self.revision_status.set(None);
        let disclosure = SharedString::from(crate::i18n::model_request_disclosure(
            settings.language,
            bound.disclosure(),
        ));
        let manifest = self.revision_manifest_of(&bound, tab_id);
        self.show_pending_consent(PendingConsent::revision(
            tab_id, bound, disclosure, manifest,
        ));
    }

    /// Withdraw the waiting Revision consent: the card is modal, one at a
    /// time, so no transport is out beside it.
    pub fn cancel_revision(&self) {
        self.cancel_pending_consent_of(RequestKind::Revision);
    }

    /// Withdraw the Revision request the tab on screen owns: its transport
    /// stops and its late answer is discarded. Another tab's request is
    /// untouched.
    pub fn cancel_active_revision(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.cancel_revision_owned_by(tab_id);
        }
    }

    fn cancel_revision_for(&self, tab_id: u64) {
        self.cancel_revision_owned_by(tab_id);
    }

    pub(super) fn cancel_revision_owned_by(&self, tab_id: u64) {
        if self
            .with_pending_revision(|owner, _| owner == tab_id)
            .unwrap_or(false)
        {
            self.take_pending_revision();
        }
        if self.revision_request.owner() != Some(tab_id) {
            return;
        }
        if let Some(cancelled) = self.revision_request.cancel() {
            cancelled.store(true, Ordering::Release);
            if self.shown_status_surface() == StatusSurface::Review {
                self.clear_status();
            }
        }
    }

    /// Send the prepared Revision after one-shot consent, then expose the
    /// validated hunks for explicit per-change approval.
    pub fn send_revision(&self) {
        let Some((pending, tab_id, bound)) = self.take_pending_revision() else {
            return;
        };
        let language = self.settings.get().language;
        let disclosure = bound.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match bound.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.restore_pending_card(pending);
                self.set_revision_status(
                    flow_copy::failed(flow_copy::S::RevisionConsentRejected, language, &error),
                    true,
                );
                return;
            }
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let ticket = self
            .revision_request
            .begin(tab_id, Some(Arc::clone(&cancelled)));
        for answer in bound.answers().as_slice() {
            if matches!(answer, RevisionAnswer::Answered(_)) {
                self.record_usage(UsageEvent::ClarificationAnswered);
            }
        }
        let state = self.clone();
        self.spawn_task(async move {
            let result = blocking(move || {
                bound
                    .execute_with(authorization, &cancelled, REVISION_REQUEST_TIMEOUT)
                    .map_err(RevisionExecutionError::into_revision_error)
            })
            .await;
            if !state.revision_request.owns(ticket) {
                return;
            }
            state.revision_request.finish(ticket);
            match result {
                Ok(Ok(transport)) => state.present_revision_for(tab_id, transport.into_proposal()),
                Ok(Err(error)) => {
                    state.record_model_failure(&error);
                    state.set_revision_status_for(
                        tab_id,
                        flow_copy::revision_failed(language, &error),
                        true,
                    );
                }
                Err(error) => state.set_revision_status_for(
                    tab_id,
                    flow_copy::revision_task_failed(language, &error),
                    true,
                ),
            }
        });
    }

    /// Present `proposal` over the tab on screen, as if a Review of it had
    /// prepared the proposal: the unit tests' way in, with no provider.
    #[cfg(test)]
    pub(crate) fn present_revision(&self, proposal: RevisionProposal) {
        if let Some(tab_id) = self.active_id() {
            self.present_revision_for(tab_id, proposal);
        }
    }

    /// Show a validated proposal for per-change decisions: its hunks in the
    /// field, and a ledger placing them in the text of `tab_id`, the tab the
    /// Review read. Nothing is written until the user accepts a change.
    pub(super) fn present_revision_for(&self, tab_id: u64, proposal: RevisionProposal) {
        let mut accepted = HashMap::new();
        let hunks = proposal
            .hunks()
            .iter()
            .enumerate()
            .map(|(ordinal, hunk)| RevisionHunkView {
                ordinal,
                change_id: hunk.change_id().0,
                rationale: hunk.rationale().to_owned(),
                before: hunk.expected_source().to_owned(),
                after: hunk.replacement().to_owned(),
                accepted: *accepted
                    .entry(hunk.change_id().0)
                    .or_insert_with(|| signal(false)),
            })
            .collect::<Vec<_>>();
        let mut session = self.tab_session(tab_id).revision;
        session.ledger = Some(RevisionLedger::new(tab_id, &proposal));
        session.decisions = RevisionDecisions::for_proposal(&hunks);
        session.not_applied = 0;
        session.hunks = hunks;
        session.status = Some(
            flow_copy::S::RevisionReady
                .text(self.settings.get().language)
                .into(),
        );
        session.status_error = false;
        self.write_revision_session(tab_id, session);
    }

    fn set_revision_status(&self, message: impl Into<SharedString>, error: bool) {
        self.revision_status_error.set(error);
        self.revision_status.set(Some(message.into()));
        self.store_shown_revision_session_if_active();
    }

    /// Set `tab_id`'s Revision status; shown only when that tab is the one on
    /// screen, so a background tab's failure does not speak for this tab.
    fn set_revision_status_for(&self, tab_id: u64, message: impl Into<SharedString>, error: bool) {
        let mut session = self.tab_session(tab_id).revision;
        session.status = Some(message.into());
        session.status_error = error;
        self.write_revision_session(tab_id, session);
    }

    /// Mirror a shown status change into the store; a no-op while another
    /// tab is on screen (the change was not the shown tab's).
    fn store_shown_revision_session_if_active(&self) {
        if let Some(tab_id) = self.active_id_untracked() {
            self.store_shown_revision_session(tab_id);
        }
    }

    /// Write one change into the buffer now, as one edit: `applied` puts its
    /// replacement in place of the reviewed bytes, otherwise the reviewed
    /// bytes go back exactly. Returns whether the buffer now reads as asked;
    /// a refusal says why on the status line and changes nothing. Nothing is
    /// saved — the tab is only dirty.
    pub fn set_revision_change_applied(&self, change_id: u32, applied: bool) -> bool {
        let change = ChangeId(change_id);
        let language = self.settings.get().language;
        let mut slot = self.revision_ledger.borrow_mut();
        let Some(ledger) = slot.as_mut() else {
            drop(slot);
            self.set_revision_status(flow_copy::S::RevisionUnavailable.text(language), true);
            return false;
        };
        if ledger.applied(change) == applied {
            return true;
        }
        let Some(tab) = self.active_tab().filter(|tab| tab.id == ledger.tab_id()) else {
            drop(slot);
            self.record_usage(UsageEvent::StaleResultBlocked);
            self.set_revision_status(flow_copy::S::RevisionOtherTab.text(language), false);
            return false;
        };
        let written = match tab
            .text
            .with(|text| ledger.set_applied(change, applied, text))
        {
            Ok(written) => written,
            Err(refusal) => {
                drop(slot);
                let message = match (refusal, applied) {
                    (LedgerRefusal::UnknownChange, _) => {
                        flow_copy::S::RevisionUnknownChange.text(language)
                    }
                    (LedgerRefusal::PartChanged, true) => {
                        self.record_usage(UsageEvent::StaleResultBlocked);
                        flow_copy::S::RevisionCannotApply.text(language)
                    }
                    (LedgerRefusal::PartChanged, false) => {
                        flow_copy::S::RevisionCannotUndo.text(language)
                    }
                };
                self.set_revision_status(message, true);
                return false;
            }
        };
        // The ledger already follows the new text: `note_edit` below finds
        // nothing left to observe.
        drop(slot);
        if let Some(hunk) = self
            .revision_hunks
            .get()
            .iter()
            .find(|hunk| hunk.change_id == change_id)
        {
            // Every hunk of one change shares this signal.
            hunk.accepted.set(applied);
        }
        if let Some(text) = written {
            self.write_model_text(&tab, text);
        }
        self.set_revision_status(
            flow_copy::S::RevisionReady.text(self.settings.get().language),
            false,
        );
        true
    }

    /// Flip the hunk's change between accepted (written) and not, through the
    /// same decision path a press takes: the decision stack records the flip
    /// and the reading position moves to the flipped row.
    pub fn toggle_revision_hunk(&self, index: usize) {
        let hunks = self.revision_hunks.get();
        let Some(hunk) = hunks.get(index) else {
            return;
        };
        let accepted = !hunk.accepted.get();
        let change_id = hunk.change_id;
        let mut next = self.revision_decisions.with(|now| now.synced(&hunks));
        if next.decision(change_id) == Some(accepted) {
            return;
        }
        if !self.set_revision_change_applied(change_id, accepted) {
            return;
        }
        next.record(&hunks, index, accepted);
        self.revision_decisions.set(next);
    }

    /// Whether the hunk at `index` no longer finds its own text where it
    /// left it — an edit touched the part it covers — so it can neither be
    /// accepted nor, once accepted, taken back. Reads the tab's text, so a
    /// binding follows every edit.
    pub fn revision_hunk_part_changed(&self, index: usize) -> bool {
        let ledger = self.revision_ledger.borrow();
        let Some(ledger) = ledger.as_ref() else {
            return true;
        };
        let tab = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == ledger.tab_id())
            .cloned();
        tab.is_none_or(|tab| tab.text.with(|text| ledger.part_changed(index, text)))
    }

    /// Where the hunk at `index` sits in the text of tab `tab_id` now: the
    /// bytes of its current side, as the ledger places them. `None` when no
    /// proposal is live, when it belongs to another tab, or once an edit
    /// touched the hunk. Reads the tab's text, so a binding follows every
    /// edit.
    pub fn revision_hunk_range(&self, tab_id: u64, index: usize) -> Option<std::ops::Range<usize>> {
        let ledger = self.revision_ledger.borrow();
        let ledger = ledger.as_ref().filter(|ledger| ledger.tab_id() == tab_id)?;
        let tab = self.tab(tab_id)?;
        tab.text.with(|text| ledger.current_range(index, text))
    }

    /// The approved result of the live proposal: the text of the tab it
    /// belongs to, as it stands — every accepted change is already in it,
    /// nothing else of the proposal is. `None` when no proposal is live.
    pub fn revision_approved_text(&self) -> Option<SharedString> {
        let tab_id = self.revision_ledger.borrow().as_ref()?.tab_id();
        self.tab_untracked(tab_id)
            .map(|tab| tab.text.get_untracked())
    }

    /// Follow an edit of tab `id` with the live proposal's ledger, so each
    /// hunk the edit did not touch keeps its place. The tab on screen uses the
    /// shown ledger; a background tab's session keeps its own.
    pub(super) fn observe_revision_edit(&self, id: u64) {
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

    /// `Done`: the decisions stand as written — every accepted change is
    /// already in the buffer — and the `undecided` hunks are discarded,
    /// never written; the outcome line counts them. Nothing is saved.
    pub fn finish_revision(&self, undecided: usize) {
        if self.revision_ledger.borrow_mut().take().is_none() {
            self.set_revision_status(
                flow_copy::S::RevisionUnavailable.text(self.settings.get().language),
                true,
            );
            return;
        }
        let hunks = self.revision_hunks.get();
        let accepted_hunks = hunks.iter().filter(|hunk| hunk.accepted.get()).count() as u64;
        self.record_usage(UsageEvent::RevisionDecision {
            accepted_hunks,
            rejected_hunks: hunks.len() as u64 - accepted_hunks,
        });
        if accepted_hunks > 0 {
            self.record_usage(UsageEvent::RevisionApplied);
        }
        self.revision_hunks.set(Vec::new());
        self.revision_not_applied.set(undecided);
        let language = self.settings.get().language;
        self.set_revision_status(
            if accepted_hunks > 0 {
                flow_copy::revision_applied(language)
            } else {
                flow_copy::S::RevisionNoChanges.text(language).to_owned()
            },
            false,
        );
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
    pub(super) fn revision_field_open_untracked(&self) -> bool {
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

    /// The decided hunk count and the hunk count on screen.
    pub(crate) fn revision_counts(&self) -> (usize, usize) {
        self.revision_hunks
            .with(|hunks| self.revision_decisions.with(|now| now.counts(hunks)))
    }

    /// The docked hunk's decision: record it and write its change's text
    /// through the ledger, then bring the next undecided hunk forward once
    /// the decided one has extinguished. A decision already made the same
    /// way only steps on; a refused write records nothing. Returns whether
    /// this recorded a fresh decision, so the caller's heat extinguishes.
    pub(crate) fn revision_decide(&self, accepted: bool) -> bool {
        let hunks = self.revision_hunks.get();
        let mut next = self.revision_decisions.with(|now| now.synced(&hunks));
        let Some(index) = next.current(&hunks) else {
            return false;
        };
        // The disabled Accept and the ledger both refuse a hunk whose part
        // changed, including an edit between render and press.
        let cannot_apply = !hunks[index].accepted.get() && self.revision_hunk_part_changed(index);
        if accepted && (self.revision_is_stale() || cannot_apply) {
            return false;
        }
        let change_id = hunks[index].change_id;
        if next.decision(change_id) == Some(accepted) {
            // The same decision again: nothing to record; step on.
            next.advance(&hunks, index);
            self.revision_decisions.set(next);
            return false;
        }
        // The text first: a decision whose text the state refuses is not
        // made (the refusal is on the status line).
        if !self.set_revision_change_applied(change_id, accepted) {
            return false;
        }
        next.record(&hunks, index, accepted);
        let proposal = next.proposal;
        self.revision_decisions.set(next);
        let state = self.clone();
        set_timeout(
            Duration::from_millis(crate::ui::motion::EXTINGUISH_MS as u64),
            move || state.revision_advance_after(proposal, index),
        );
        true
    }

    /// Bring the next undecided hunk forward once the decided one has
    /// extinguished — unless the reading position moved since (a `J`,
    /// another decision, `Done`): then what moved it stands.
    fn revision_advance_after(&self, proposal: u64, decided: usize) {
        let hunks = self.revision_hunks.get();
        self.revision_decisions.update(|now| {
            if now.proposal != proposal || now.current != decided {
                return;
            }
            let mut synced = now.synced(&hunks);
            synced.advance(&hunks, decided);
            *now = synced;
        });
    }

    /// Take the last decision back together with its text: the change
    /// returns to what it was decided as before it (its reviewed bytes,
    /// unless an earlier decision accepted it). When the state refuses — the
    /// accepted text was edited since — the decision stays and the status
    /// line says why.
    pub(crate) fn revision_undo(&self) {
        let hunks = self.revision_hunks.get();
        let mut taken_back = self.revision_decisions.with(|now| now.synced(&hunks));
        let Some(change_id) = taken_back.undo() else {
            return;
        };
        let applied = taken_back.decision(change_id) == Some(true);
        if self.set_revision_change_applied(change_id, applied) {
            self.revision_decisions.set(taken_back);
        }
    }

    /// Move the reading position by `step` hunks (`J` / `K`).
    pub(crate) fn revision_move_by(&self, step: isize) {
        let hunks = self.revision_hunks.get();
        self.revision_decisions.update(|now| {
            let mut synced = now.synced(&hunks);
            let Some(current) = synced.current(&hunks) else {
                return;
            };
            let last = hunks.len() as isize - 1;
            synced.current = (current as isize + step).clamp(0, last) as usize;
            *now = synced;
        });
    }

    /// Move the reading position to hunk `index` (a pressed row).
    pub(crate) fn revision_move_to(&self, index: usize) {
        let hunks = self.revision_hunks.get();
        self.revision_decisions.update(|now| {
            let mut synced = now.synced(&hunks);
            let Some(current) = synced.current(&hunks) else {
                return;
            };
            synced.current = index.min(hunks.len() - 1);
            if synced.current == current {
                return;
            }
            *now = synced;
        });
    }

    /// `Done`, with the hunks still undecided counted as discarded.
    pub(crate) fn revision_done(&self) {
        let (decided, all) = self.revision_counts();
        self.finish_revision(all - decided);
    }

    /// Whether `Ctrl+Enter` is `Done` (else it is `Review`): only while a
    /// proposal is on screen and fresh, so the shortcut keeps starting a
    /// Review from every other state.
    pub(crate) fn revision_done_applies(&self) -> bool {
        !self.revision_hunks.with(|hunks| hunks.is_empty()) && !self.revision_is_stale()
    }
}

/// One decision on one change, oldest first; the last record of a change id
/// is what it is decided as, and `current_before` restores the reading
/// position on `Undo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RevisionDecision {
    change_id: u32,
    accepted: bool,
    current_before: usize,
}

/// One tab's Revision decisions between rebuilds: which proposal they belong
/// to and which hunk holds the reading position. A proposal is its hunks'
/// content, so a new or re-rolled one never inherits a decision.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct RevisionDecisions {
    proposal: u64,
    current: usize,
    decisions: Vec<RevisionDecision>,
}

impl RevisionDecisions {
    /// A fresh set bound to `hunks`' proposal.
    pub(super) fn for_proposal(hunks: &[RevisionHunkView]) -> RevisionDecisions {
        RevisionDecisions {
            proposal: proposal_id(hunks),
            ..RevisionDecisions::default()
        }
    }

    /// This set, made for `hunks`: a reset one when they are not the proposal
    /// it belongs to (a new run, whose outcome is the user's to see).
    pub(crate) fn synced(&self, hunks: &[RevisionHunkView]) -> RevisionDecisions {
        if self.proposal == proposal_id(hunks) {
            self.clone()
        } else {
            RevisionDecisions {
                proposal: proposal_id(hunks),
                ..RevisionDecisions::default()
            }
        }
    }

    /// The hunk in the reading position, clamped to the proposal.
    pub(crate) fn current(&self, hunks: &[RevisionHunkView]) -> Option<usize> {
        (!hunks.is_empty()).then(|| self.current.min(hunks.len() - 1))
    }

    /// What the change is decided as, if it is.
    pub(crate) fn decision(&self, change_id: u32) -> Option<bool> {
        self.decisions
            .iter()
            .rev()
            .find(|decision| decision.change_id == change_id)
            .map(|decision| decision.accepted)
    }

    /// Whether the hunk at `index` has a decided change.
    pub(crate) fn decided(&self, hunks: &[RevisionHunkView], index: usize) -> bool {
        hunks
            .get(index)
            .is_some_and(|hunk| self.decision(hunk.change_id).is_some())
    }

    /// The index of the hunk in the reading position: the field docks the
    /// current hunk whether or not it is decided, so nothing is ever decided
    /// without being on screen.
    pub(crate) fn docked(&self, hunks: &[RevisionHunkView]) -> Option<usize> {
        self.current(hunks)
    }

    /// Whether the docked hunk is one whose change is still to be judged —
    /// the only thing that stays HOT.
    pub(crate) fn undecided(&self, hunks: &[RevisionHunkView]) -> bool {
        self.docked(hunks)
            .is_some_and(|index| !self.decided(hunks, index))
    }

    /// Whether any decision was recorded (the `Undo` control).
    pub(crate) fn has_decisions(&self) -> bool {
        !self.decisions.is_empty()
    }

    /// Record a decision about the hunk at `index`, keeping the reading
    /// position on it (the docked proposal extinguishes first; [`advance`]
    /// then brings the next undecided hunk forward).
    ///
    /// [`advance`]: RevisionDecisions::advance
    fn record(&mut self, hunks: &[RevisionHunkView], index: usize, accepted: bool) {
        let Some(hunk) = hunks.get(index) else {
            return;
        };
        self.decisions.push(RevisionDecision {
            change_id: hunk.change_id,
            accepted,
            current_before: self.current,
        });
        self.current = index;
    }

    /// Move the reading position to the next undecided hunk after `from`
    /// (wrapping, so hunks left undecided above are still reached), else keep
    /// it on `from`.
    fn advance(&mut self, hunks: &[RevisionHunkView], from: usize) {
        let next = (from + 1..hunks.len())
            .chain(0..from.min(hunks.len()))
            .find(|&index| !self.decided(hunks, index));
        match next {
            Some(next) => self.current = next,
            None if !hunks.is_empty() => self.current = from.min(hunks.len() - 1),
            None => {}
        }
    }

    /// Take the last decision back: the change returns to what it was decided
    /// as before it, and the reading position to where it was.
    fn undo(&mut self) -> Option<u32> {
        let decision = self.decisions.pop()?;
        self.current = decision.current_before;
        Some(decision.change_id)
    }

    /// The decided hunk count and the hunk count.
    pub(crate) fn counts(&self, hunks: &[RevisionHunkView]) -> (usize, usize) {
        let decided = hunks
            .iter()
            .filter(|hunk| self.decision(hunk.change_id).is_some())
            .count();
        (decided, hunks.len())
    }
}

/// The identity of a proposal: its hunks' content.
fn proposal_id(hunks: &[RevisionHunkView]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hunks.len().hash(&mut hasher);
    for hunk in hunks {
        hunk.ordinal.hash(&mut hasher);
        hunk.change_id.hash(&mut hasher);
        hunk.before.hash(&mut hasher);
        hunk.after.hash(&mut hasher);
        hunk.rationale.hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk(
        ordinal: usize,
        change_id: u32,
        rationale: &str,
        before: &str,
        after: &str,
    ) -> RevisionHunkView {
        RevisionHunkView {
            ordinal,
            change_id,
            rationale: rationale.to_owned(),
            before: before.to_owned(),
            after: after.to_owned(),
            accepted: signal(false),
        }
    }

    fn two_hunks() -> Vec<RevisionHunkView> {
        vec![
            hunk(
                0,
                0,
                "Tighten the promise.",
                "compiles but",
                "compiles, but",
            ),
            hunk(1, 1, "Name the check.", "no check", "one check"),
        ]
    }

    #[test]
    fn decisions_advance_undo_and_reset_with_the_proposal() {
        // The hunks carry signals; the model below never reads them, but
        // making them needs a reactive runtime (what a component runs in).
        let runtime = nsh_core::element::Runtime::default();
        let _entered = runtime.enter();
        let hunks = two_hunks();
        let mut session = RevisionDecisions::default().synced(&hunks);
        assert_eq!(session.proposal, proposal_id(&hunks));
        assert_eq!(session.docked(&hunks), Some(0));
        assert_eq!(session.counts(&hunks), (0, 2));

        session.record(&hunks, 0, true);
        assert_eq!(session.decision(0), Some(true));
        assert_eq!(session.counts(&hunks), (1, 2));
        assert_eq!(
            session.docked(&hunks),
            Some(0),
            "a decided hunk stays in the reading position until the next one"
        );
        assert!(!session.undecided(&hunks), "it is not what stays HOT");
        session.advance(&hunks, 0);
        assert_eq!(session.docked(&hunks), Some(1));
        assert!(session.undecided(&hunks));
        assert_eq!(session.current, 1);

        session.record(&hunks, 1, false);
        session.advance(&hunks, 1);
        assert_eq!(session.counts(&hunks), (2, 2));
        assert_eq!(
            session.docked(&hunks),
            Some(1),
            "with nothing undecided left, the last one stays docked"
        );
        assert!(!session.undecided(&hunks));

        assert_eq!(session.undo(), Some(1));
        assert_eq!(session.current, 1, "undo restores the reading position");
        assert_eq!(session.docked(&hunks), Some(1));
        assert!(session.undecided(&hunks));

        // A re-decision overrides; the last record of a change id wins.
        session.record(&hunks, 1, true);
        assert_eq!(session.decision(1), Some(true));
        assert_eq!(session.counts(&hunks), (2, 2));

        // Another proposal never inherits a decision.
        let other = vec![hunk(
            0,
            0,
            "Another take.",
            "compiles but",
            "compiles cleanly",
        )];
        let fresh = session.synced(&other);
        assert_eq!(fresh.counts(&other), (0, 1));
        assert_eq!(fresh.docked(&other), Some(0));
        assert_ne!(fresh.proposal, session.proposal);
    }
}
