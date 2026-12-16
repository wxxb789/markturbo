//! Preparing, disclosing, scope-switching, sending, and cancelling a Review,
//! plus the manifest projection the consent card reads.

use super::*;

mod session;
mod view;

pub(crate) use session::ReviewSessionSnapshot;
pub use view::{
    ReviewFailure, ReviewFindingView, ReviewQuestionView, ReviewSection, ReviewUnavailable,
    ReviewView,
};

impl AppState {
    /// Prepare one Review: bind the frozen document request, resolve the
    /// configured endpoint and credential, and show the exact disclosure.
    /// Nothing leaves the machine until [`send_review`](Self::send_review).
    /// A Review in flight on another document waits its turn, and says so.
    pub fn start_review(&self) {
        if self.review_busy_elsewhere() {
            self.notify_review_waiting();
            return;
        }
        self.prepare_review(false);
    }

    /// Prepare one Review of exactly the active source editor's selection:
    /// the request, the disclosure and the bytes are the selected text's
    /// alone. Without a non-empty selection nothing is prepared.
    pub fn start_review_selection(&self) {
        if self.review_busy_elsewhere() {
            self.notify_review_waiting();
            return;
        }
        self.prepare_review(true);
    }

    /// The non-empty primary selection the mounted source editor of `tab`
    /// shows now, as byte offsets into `text`. A hidden editor's selection is
    /// not reviewable, and an editor for other text selects nothing.
    pub(super) fn selection_in(&self, tab: &Tab, text: &str) -> Option<(usize, usize)> {
        if self.shows_full_preview() {
            return None;
        }
        let (owner, editor) = self.mounted_source_editor()?;
        let api = editor.api::<EditorApi>().filter(|_| owner == tab.id)?;
        // The editor holds the text with its line breaks as `\n`.
        if api.value() != text.replace("\r\n", "\n").replace('\r', "\n") {
            return None;
        }
        let primary = api.selections().pop()?;
        SourceSelection {
            anchor: (primary.anchor.line, primary.anchor.column),
            head: (primary.head.line, primary.head.column),
        }
        .byte_range(text)
    }

    /// [`start_review`](Self::start_review) for the whole document, or for
    /// the selection with `selection`.
    pub(super) fn prepare_review(&self, selection: bool) {
        // One Review is in flight app-wide. This tab's own request is
        // replaced, so its generation goes first; another document's request
        // is not this tab's to touch (the entry points wait and say why).
        let active = self.active_id_untracked();
        if let Some(owner) = self.review_request.owner().map(|origin| origin.tab_id) {
            if Some(owner) == active {
                self.cancel_review_owned_by(owner);
            } else {
                return;
            }
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let language = self.settings.get().language;
        let origin = ReviewOrigin {
            tab_id: tab.id,
            snapshot: SourceSnapshot::new(tab.revision.get(), 0),
        };
        let settings = self.settings_snapshot();
        let review_language = match settings.language {
            Language::Chinese => ReviewLanguage::SimplifiedChinese,
            Language::English => ReviewLanguage::English,
        };
        let prepared = match PreparedReview::from_settings(&settings, self.credential_vault()) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.set_review_unavailable(match error {
                    ReviewError::UnsupportedConfiguredProvider
                    | ReviewError::InvalidEndpoint { .. }
                    | ReviewError::CredentialAccess { .. }
                    | ReviewError::MissingCredential { .. }
                    | ReviewError::NoAvailableCredential => ReviewUnavailable::NotSetUp,
                    _ => ReviewUnavailable::Unpreparable,
                });
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewUnavailable,
                    language,
                    &error,
                ));
                return;
            }
        };
        let lens = ArtifactLens::infer_from_path(&tab.path);
        if selection && lens == ArtifactLens::AgentSkill {
            self.notify_held(SharedString::from(
                flow_copy::S::ReviewSkillWhole.text(language),
            ));
            return;
        }
        let text = tab.text.get().to_string();
        let captured = self.selection_in(&tab, &text);
        if selection && captured.is_none() {
            self.notify_held(SharedString::from(
                flow_copy::S::ReviewSelectionNeeded.text(language),
            ));
            return;
        }
        let range = captured.map(|(start, end)| start..end);
        let built = build_review_request(
            ReviewRequestBuildRequest::new(
                if selection {
                    ReviewTarget::Selection
                } else {
                    ReviewTarget::Document
                },
                lens,
                Some(&tab.path),
                &text,
                range.as_ref(),
                SourceSnapshot::new(tab.revision.get(), 0),
                tab.dirty.get(),
            )
            .with_skill_origin(tab.loaded.borrow().skill_origin.as_ref()),
        );
        let mut request = match built {
            Ok(built) => built.into_parts().0,
            Err(error) => {
                self.set_review_unavailable(ReviewUnavailable::Unpreparable);
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    language,
                    &error,
                ));
                return;
            }
        };
        // A selection leaves alone: Effective Agent Context belongs to the
        // whole artifact.
        if !selection {
            request = match self.attach_selected_context(request, &tab.path, language) {
                Ok(request) => request,
                Err(()) => return,
            };
        }
        let context_included = request.effective_agent_context.is_some();
        let bound = match prepared.bind_document_request(request, review_language) {
            Ok(bound) => bound,
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    language,
                    &error,
                ));
                return;
            }
        };
        let disclosure =
            crate::i18n::model_request_disclosure(settings.language, bound.disclosure());
        let manifest = self.review_manifest_of(&bound, &tab.path, context_included);
        // The selection is offered only where a selection can be bound: an
        // Agent Skill package is reviewed whole.
        let selectable = matches!(bound.request().source, ReviewSource::Document { .. });
        // Nothing past the validation can fail: park the session this
        // preparation replaces, then commit it.
        self.park_review_session();
        self.close_context();
        *self.review_binding.borrow_mut() = None;
        self.review_selection.set(captured.filter(|_| selectable));
        self.show_pending_consent(PendingConsent::review(
            bound,
            origin,
            SharedString::from(disclosure),
            manifest,
        ));
        self.review_open.set(true);
        self.sync_undo_surface();
    }

    /// Attach the resolved Effective Agent Context for `target` when one is
    /// selected; reports context selection or request rejection errors directly.
    fn attach_selected_context(
        &self,
        request: ReviewRequest,
        target: &Path,
        language: Language,
    ) -> Result<ReviewRequest, ()> {
        let context = match self.context_selection(target) {
            Ok(Some(context)) => context,
            Ok(None) => return Ok(request),
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ContextSelectionRejected,
                    language,
                    &error,
                ));
                return Err(());
            }
        };
        request
            .with_effective_agent_context(context)
            .map_err(|error| {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ContextRequestRejected,
                    language,
                    &error,
                ));
            })
    }

    /// Whether the waiting Review consent may be bound to the source
    /// selection captured when it was prepared (the `Selection` scope).
    pub fn review_consent_offers_selection(&self) -> bool {
        self.review_selection.get().is_some() && self.review_consent_target().is_some()
    }

    /// Whether the waiting Review consent may also be bound with its selected
    /// Effective Agent Context (the `Document + context` scope).
    pub fn review_consent_offers_context(&self) -> bool {
        self.review_consent_target()
            .is_some_and(|target| self.context_selection(&target).ok().flatten().is_some())
    }

    /// The file the waiting Review consent was bound for, while its tab is
    /// still open.
    fn review_consent_target(&self) -> Option<PathBuf> {
        let origin = self.with_pending_review(|_, origin| origin)?;
        self.tab(origin.tab_id).map(|tab| tab.path.clone())
    }

    /// The selected Effective Agent Context a binding for `target` may carry,
    /// when one is resolved and selected for that exact file. `Err` is the
    /// selection the request boundary rejects: the caller says so.
    fn context_selection(&self, target: &Path) -> Result<Option<SelectedContext>, String> {
        let Some(context) = self.resolved_context() else {
            return Ok(None);
        };
        if context.input.target != target {
            return Ok(None);
        }
        let selected = self.selected_context();
        if selected.is_empty() {
            return Ok(None);
        }
        context
            .select_sources(&selected)
            .map(Some)
            .map_err(|error| error.to_string())
    }

    /// The frozen Review behind the waiting consent, stripped back to its
    /// pre-context form, with the file it was bound for, its origin, and its
    /// language.
    fn review_base(&self) -> Option<(PathBuf, ReviewOrigin, ReviewRequest, ReviewLanguage)> {
        let (origin, mut request, language) = self.with_pending_review(|bound, origin| {
            (origin, bound.request().clone(), bound.language())
        })?;
        let target = self.tab(origin.tab_id).map(|tab| tab.path.clone())?;
        request.effective_agent_context = None;
        Some((target, origin, request, language))
    }

    /// Re-arm the waiting Review consent for another outbound scope: rebuild
    /// the same frozen request over the captured selection, the whole
    /// document, or the document with the selected Effective Agent Context,
    /// and disclose the new scope. Nothing is authorized; the next send needs
    /// a fresh hold.
    pub fn set_review_consent_scope(&self, choice: ReviewScopeChoice) {
        let Some((target, origin, base, language)) = self.review_base() else {
            return;
        };
        let copy_language = self.settings.get().language;
        let scope = match choice {
            ReviewScopeChoice::Selection => {
                let Some((start, end)) = self.review_selection.get() else {
                    return;
                };
                match ByteRange::new(start as u64, end as u64) {
                    Ok(range) => ReviewScope::selection(range),
                    Err(error) => {
                        self.notify_review_error(flow_copy::failed(
                            flow_copy::S::ReviewRequestRejected,
                            copy_language,
                            &error,
                        ));
                        return;
                    }
                }
            }
            ReviewScopeChoice::Document | ReviewScopeChoice::DocumentWithContext => {
                match base.scope {
                    ReviewScope::Selection { .. } => ReviewScope::Document,
                    whole => whole,
                }
            }
        };
        let mut request = match ReviewRequest::new(base.lens, scope, base.source, base.snapshot) {
            Ok(request) => request,
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    copy_language,
                    &error,
                ));
                return;
            }
        };
        if choice == ReviewScopeChoice::DocumentWithContext {
            let Ok(with_context) = self.attach_selected_context(request, &target, copy_language)
            else {
                return;
            };
            if with_context.effective_agent_context.is_none() {
                return;
            }
            request = with_context;
        }
        let settings = self.settings_snapshot();
        let prepared = match PreparedReview::from_settings(&settings, self.credential_vault()) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewUnavailable,
                    copy_language,
                    &error,
                ));
                self.cancel_review();
                return;
            }
        };
        let context_included = request.effective_agent_context.is_some();
        let bound = match prepared.bind_document_request(request, language) {
            Ok(bound) => bound,
            Err(error) => {
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewRequestRejected,
                    copy_language,
                    &error,
                ));
                self.cancel_review();
                return;
            }
        };
        let disclosure =
            crate::i18n::model_request_disclosure(settings.language, bound.disclosure());
        let manifest = self.review_manifest_of(&bound, &target, context_included);
        self.show_pending_consent(PendingConsent::review(
            bound,
            origin,
            SharedString::from(disclosure),
            manifest,
        ));
    }

    /// The manifest one bound Review discloses: the document and its named
    /// sources, or every file of the Agent Skill package.
    fn review_manifest_of(
        &self,
        bound: &PreparedDocumentReviewRequest,
        path: &Path,
        context_included: bool,
    ) -> OutboundConsent {
        self.manifest_sources(|sources| {
            let excluded = sources.excluded_sources(path, context_included);
            sources.review_manifest(bound, Some(path), excluded)
        })
    }

    /// The manifest one bound Revision discloses: the reviewed document, the
    /// Review it builds on and the answers it carries.
    pub(super) fn revision_manifest_of(
        &self,
        bound: &PreparedRevisionRequest,
        tab_id: u64,
    ) -> OutboundConsent {
        let path = self.tab(tab_id).map(|tab| tab.path.clone());
        self.manifest_sources(|sources| sources.revision_manifest(bound, path.as_deref()))
    }

    /// Send the prepared request. Consent is one-shot and bound to the
    /// disclosure the user just saw.
    pub fn send_review(&self) {
        let Some((pending, bound, origin)) = self.take_pending_review() else {
            return;
        };
        let binding = origin;
        let revision_request = bound.request().clone();
        let partial = revision_request
            .source
            .package()
            .is_some_and(|package| package.is_partial());
        let revision_language = bound.language();
        let disclosure = bound.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match bound.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.restore_pending_card(pending);
                self.notify_review_error(flow_copy::failed(
                    flow_copy::S::ReviewConsentRejected,
                    self.settings.get().language,
                    &error,
                ));
                return;
            }
        };

        self.review_view.set(None);
        self.clear_review_unavailable_for(origin.tab_id);
        self.review_snapshot.borrow_mut().take();
        // The sent Review replaces this tab's old result, its binding and the
        // Revision built from it: the in-flight Revision transport ends here,
        // when the new Review is sent, not while its consent card waits.
        self.update_tab_session(origin.tab_id, |session| {
            session.view = None;
            session.binding = None;
        });
        *self.review_binding.borrow_mut() = None;
        self.reset_revision_for(origin.tab_id);
        let ticket = self.review_request.begin(origin, None);
        self.record_usage(UsageEvent::review_started(&revision_request));
        let started = Instant::now();
        let state = self.clone();
        let revision = self
            .tab(origin.tab_id)
            .map(|tab| tab.revision)
            .unwrap_or_else(|| signal(0));
        self.spawn_task(async move {
            let result = blocking(move || bound.execute(authorization)).await;
            let stale = !state.review_request.owns(ticket);
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::review_generation_checked();
            if stale {
                // Withdrawn (or replaced) while the request was out: its
                // answer is not this surface's to show, and it must not touch
                // the view, the revision context or the busy flag.
                return;
            }
            state.review_request.finish(ticket);
            state.review_slot_idle();
            let (mut view, binding) = match result {
                Ok(Ok(transport)) => {
                    state.record_usage(UsageEvent::ReviewCompleted(
                        ReviewDurationBucket::from_duration(started.elapsed()),
                    ));
                    let stale = transport.result.snapshot.revision != revision.get();
                    if let Some(output) = transport.result.output.clone() {
                        state.set_revision_context(
                            origin,
                            revision_request,
                            output,
                            revision_language,
                        );
                    }
                    let mut view = ReviewView::from_result(
                        &transport.result,
                        stale,
                        state.settings.get().language,
                    );
                    view.partial = partial;
                    (view, Some(binding))
                }
                Ok(Err(error)) => {
                    state.record_model_failure(&error);
                    (
                        ReviewView::from_error(&error, state.settings.get().language),
                        None,
                    )
                }
                Err(error) => (
                    ReviewView {
                        status: crate::i18n::t(
                            state.settings.get().language,
                            crate::i18n::Key::ReviewFailed,
                        )
                        .to_owned(),
                        diagnostic: Some(error.to_string()),
                        ..ReviewView::default()
                    },
                    None,
                ),
            };
            view.tab_id = Some(origin.tab_id);
            state.set_review_result(view, binding);
        });
    }

    /// Withdraw the prepared request before it is sent. A parked Review
    /// session comes back unchanged — result, binding, selection scope and
    /// Revision state — and its staleness is recomputed against the
    /// document; a cancel with nothing parked keeps the shown result, or
    /// closes the field cleanly.
    pub fn cancel_review(&self) {
        self.cancel_pending_consent_of(RequestKind::Review);
        self.review_slot_idle();
        if let Some(session) = self.review_snapshot.borrow_mut().take() {
            self.restore_review_session(session);
            self.sync_undo_surface();
            return;
        }
        if self.review_view.get().is_some() {
            self.review_open.set(true);
        } else {
            self.clear_review_unavailable();
            self.review_open.set(false);
            self.focus_editor();
        }
        self.sync_undo_surface();
    }

    /// Withdraw the Review request the tab on screen owns: the task's
    /// generation becomes stale, so when the model answers it writes nothing
    /// — no view, no revision context, no busy flag. What the user cancelled
    /// stays cancelled, and the notice says so without claiming a recall.
    pub fn cancel_review_in_flight(&self) {
        let Some(tab_id) = self
            .review_request
            .owner()
            .filter(|origin| self.active_id_untracked() == Some(origin.tab_id))
            .map(|origin| origin.tab_id)
        else {
            return;
        };
        self.cancel_review_owned_by(tab_id);
        self.cancel_review();
        self.notify_at(
            StatusSurface::Editor,
            StatusKind::Info,
            flow_copy::S::CancelledNothingApplied.text(self.settings.get().language),
        );
    }
}
