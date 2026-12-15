//! Revision workflow: preparing and sending a Revision request from a Review,
//! applying or undoing hunks through the ledger, and driving the decision loop.

use super::*;

mod decisions;
mod session;

pub(crate) use decisions::RevisionDecisions;
pub(crate) use session::{RevisionContext, RevisionSession};
pub use session::{RevisionHunkView, RevisionQuestionView};

impl AppState {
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
        let Some(context) = self.revision_context.borrow().clone() else {
            self.set_revision_status(
                flow_copy::S::RevisionUnavailable.text(self.settings.get().language),
                true,
            );
            return;
        };
        let current = self.tab(context.tab_id).map(|tab| tab.revision.get());
        if current != Some(context.revision) {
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
        let bound = match prepared.bind_revision_request(
            context.request,
            context.output,
            answers,
            context.language,
        ) {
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
        let manifest = self.revision_manifest_of(&bound, context.tab_id);
        self.show_pending_consent(PendingConsent::revision(
            context.tab_id,
            bound,
            disclosure,
            manifest,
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
            self.write_revision_text(&tab, text, change_id, applied);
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
        let tab = self.tab(ledger.tab_id());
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
        let proposal = next.proposal();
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
            if let Some(advanced) = now.advance_if_still_at(&hunks, proposal, decided) {
                *now = advanced;
            }
        });
    }

    /// Take the last decision back together with its text: the change
    /// returns to what it was decided as before it (its reviewed bytes,
    /// unless an earlier decision accepted it). When the state refuses — the
    /// accepted text was edited since — the decision stays and the status
    /// line says why.
    pub(crate) fn revision_undo(&self) -> bool {
        let hunks = self.revision_hunks.get();
        let mut taken_back = self.revision_decisions.with(|now| now.synced(&hunks));
        let Some(change_id) = taken_back.undo() else {
            return false;
        };
        let applied = taken_back.decision(change_id) == Some(true);
        if self.set_revision_change_applied(change_id, applied) {
            self.revision_decisions.set(taken_back);
            return true;
        }
        false
    }

    /// Whether `Mod+Z` belongs to the Revision ledger right now: a proposal
    /// is visible and a decision has been recorded. Until a decision exists
    /// there is nothing for the ledger to take back, so the tab's own history
    /// keeps the key.
    pub(crate) fn revision_undo_owns_key(&self) -> bool {
        !self.revision_hunks.with(Vec::is_empty)
            && self
                .revision_decisions
                .with(|decisions| decisions.has_decisions())
    }

    /// Move the reading position by `step` hunks (`J` / `K`).
    pub(crate) fn revision_move_by(&self, step: isize) {
        let hunks = self.revision_hunks.get();
        self.revision_decisions.update(|now| {
            let mut synced = now.synced(&hunks);
            if synced.move_by(&hunks, step) {
                *now = synced;
            }
        });
    }

    /// Move the reading position to hunk `index` (a pressed row).
    pub(crate) fn revision_move_to(&self, index: usize) {
        let hunks = self.revision_hunks.get();
        self.revision_decisions.update(|now| {
            let mut synced = now.synced(&hunks);
            if synced.move_to(&hunks, index) {
                *now = synced;
            }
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
