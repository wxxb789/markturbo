//! The Revision session: preparing from a Review, hunk decisions, applying edits
//! and the per-tab presentation.

use super::*;

impl AppState {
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
            .or_else(|| self.active.get_untracked())
        else {
            return;
        };
        self.reset_revision_for(tab_id);
    }

    /// Clear `tab_id`'s Revision session; the shown signals only when that tab
    /// is the one on screen.
    pub(super) fn reset_revision_for(&self, tab_id: u64) {
        self.revision_sessions.borrow_mut().remove(&tab_id);
        if self.active.get_untracked() == Some(tab_id) {
            self.show_revision_session(&RevisionSession::default());
        }
        self.cancel_revision_for(tab_id);
    }

    /// Build a Revision request from the frozen Review output and the answer
    /// states shown in the panel, then disclose it before any send. Nothing
    /// happens once the text changed since the Review: the Review describes
    /// text that is gone, and Review again is the only next step.
    pub fn start_revision(&self) {
        if self.revision_cancellation.borrow().is_some() {
            if self.revision_busy_elsewhere.get_untracked() {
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
        let settings = self.settings.get();
        let prepared = match PreparedReview::from_settings(&settings, &self.vault) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_review_failure(&error);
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
        self.revision_consent.set(Some(SharedString::from(
            crate::i18n::model_request_disclosure(settings.language, bound.disclosure()),
        )));
        let manifest = self.revision_manifest_of(&bound, tab_id);
        self.revision_manifest.set(Some(manifest));
        *self.pending_revision.borrow_mut() = Some((tab_id, bound));
    }

    /// Withdraw the waiting Revision consent: the card is modal, one at a
    /// time, so no transport is out beside it.
    pub fn cancel_revision(&self) {
        if self.pending_revision.borrow_mut().take().is_some() {
            self.revision_consent.set(None);
            self.revision_manifest.set(None);
        }
    }

    /// Withdraw the Revision request the tab on screen owns: its transport
    /// stops and its late answer is discarded. Another tab's request is
    /// untouched.
    pub fn cancel_active_revision(&self) {
        if let Some(tab_id) = self.active.get_untracked() {
            self.cancel_revision_owned_by(tab_id);
        }
    }

    fn cancel_revision_for(&self, tab_id: u64) {
        self.cancel_revision_owned_by(tab_id);
    }

    pub(super) fn cancel_revision_owned_by(&self, tab_id: u64) {
        if self
            .pending_revision
            .borrow()
            .as_ref()
            .is_some_and(|(owner, _)| *owner == tab_id)
        {
            *self.pending_revision.borrow_mut() = None;
            self.revision_consent.set(None);
            self.revision_manifest.set(None);
        }
        let in_flight = self
            .revision_cancellation
            .borrow()
            .as_ref()
            .is_some_and(|(owner, _)| *owner == tab_id);
        if !in_flight {
            return;
        }
        self.revision_generation
            .set(self.revision_generation.get().wrapping_add(1));
        if let Some((_, cancelled)) = self.revision_cancellation.borrow_mut().take() {
            cancelled.store(true, Ordering::Release);
            if self.status_surface.get_untracked() == StatusSurface::Review {
                self.clear_status();
            }
        }
        self.refresh_revision_busy();
    }

    /// Send the prepared Revision after one-shot consent, then expose the
    /// validated hunks for explicit per-change approval.
    pub fn send_revision(&self) {
        let Some((tab_id, bound)) = self.pending_revision.borrow_mut().take() else {
            return;
        };
        let language = self.settings.get().language;
        let generation = self.revision_generation.get();
        let disclosure = bound.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match bound.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.set_revision_status(
                    flow_copy::failed(flow_copy::S::RevisionConsentRejected, language, &error),
                    true,
                );
                return;
            }
        };
        self.revision_consent.set(None);
        self.revision_manifest.set(None);
        let cancelled = Arc::new(AtomicBool::new(false));
        *self.revision_cancellation.borrow_mut() = Some((tab_id, Arc::clone(&cancelled)));
        self.refresh_revision_busy();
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
            if state.revision_generation.get() != generation {
                return;
            }
            state.revision_cancellation.borrow_mut().take();
            state.refresh_revision_busy();
            match result {
                Ok(Ok(transport)) => state.present_revision_for(tab_id, transport.into_proposal()),
                Ok(Err(error)) => {
                    if matches!(
                        error,
                        RevisionError::Timeout
                            | RevisionError::TransportUnavailable
                            | RevisionError::RequestFailed { .. }
                            | RevisionError::MissingResponseText
                            | RevisionError::ResponseTooLarge
                            | RevisionError::MalformedResponse
                    ) {
                        state.record_usage(UsageEvent::ProviderFailure);
                    }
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
        if let Some(tab_id) = self.active.get() {
            self.present_revision_for(tab_id, proposal);
        }
    }

    /// Arm `tab_id`'s Revision as in flight for a probe: the projection and
    /// the per-tab cancel paths then read a real owner, with no provider.
    #[cfg(test)]
    pub(crate) fn arm_revision_in_flight(&self, tab_id: u64) {
        let cancelled = Arc::new(AtomicBool::new(false));
        *self.revision_cancellation.borrow_mut() = Some((tab_id, cancelled));
        self.refresh_revision_busy();
    }

    /// Take `tab_id`'s Revision out of flight for a probe, as its task would
    /// when the answer lands.
    #[cfg(test)]
    pub(crate) fn finish_revision_in_flight(&self, tab_id: u64) {
        let owned = self
            .revision_cancellation
            .borrow()
            .as_ref()
            .is_some_and(|(owner, _)| *owner == tab_id);
        if owned {
            self.revision_cancellation.borrow_mut().take();
        }
        self.refresh_revision_busy();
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
            .collect();
        let mut session = self
            .revision_sessions
            .borrow()
            .get(&tab_id)
            .cloned()
            .unwrap_or_default();
        session.ledger = Some(RevisionLedger::new(tab_id, &proposal));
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
        let mut session = self
            .revision_sessions
            .borrow()
            .get(&tab_id)
            .cloned()
            .unwrap_or_default();
        session.status = Some(message.into());
        session.status_error = error;
        self.write_revision_session(tab_id, session);
    }

    /// Mirror a shown status change into the store; a no-op while another
    /// tab is on screen (the change was not the shown tab's).
    fn store_shown_revision_session_if_active(&self) {
        if let Some(tab_id) = self.active.get_untracked() {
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

    /// Flip the hunk's change between accepted (written) and not.
    pub fn toggle_revision_hunk(&self, index: usize) {
        if let Some(hunk) = self.revision_hunks.get().get(index) {
            self.set_revision_change_applied(hunk.change_id, !hunk.accepted.get());
        }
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
        let tab = self
            .tabs
            .get()
            .iter()
            .find(|tab| tab.id == tab_id)
            .cloned()?;
        tab.text.with(|text| ledger.current_range(index, text))
    }

    /// The approved result of the live proposal: the text of the tab it
    /// belongs to, as it stands — every accepted change is already in it,
    /// nothing else of the proposal is. `None` when no proposal is live.
    pub fn revision_approved_text(&self) -> Option<SharedString> {
        let tab_id = self.revision_ledger.borrow().as_ref()?.tab_id();
        self.tabs
            .get_untracked()
            .iter()
            .find(|tab| tab.id == tab_id)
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
            if let Some(tab) = self.tabs.get().iter().find(|tab| tab.id == id) {
                tab.text.with(|text| ledger.observe(text));
            }
        };
        if self.active.get_untracked() == Some(id) {
            let mut slot = self.revision_ledger.borrow_mut();
            if let Some(ledger) = slot.as_mut() {
                edit(ledger);
            }
            return;
        }
        let mut sessions = self.revision_sessions.borrow_mut();
        if let Some(ledger) = sessions
            .get_mut(&id)
            .and_then(|session| session.ledger.as_mut())
        {
            edit(ledger);
        }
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

    /// Whether the live proposal belongs to a tab other than the one on
    /// screen: its hunks are placed in that tab's text, so nothing can be
    /// decided into this one. An edit to the proposal's own tab does not
    /// make the whole proposal stale — each hunk the edit touched says so on
    /// its own ([`revision_hunk_part_changed`](Self::revision_hunk_part_changed)).
    pub fn revision_is_stale(&self) -> bool {
        let ledger = self.revision_ledger.borrow();
        ledger
            .as_ref()
            .is_some_and(|ledger| self.active.get() != Some(ledger.tab_id()))
    }
}
