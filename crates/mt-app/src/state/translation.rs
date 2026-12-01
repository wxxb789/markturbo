//! The document translation request lifecycle: one request in flight app-wide,
//! results bound to their origin tab.

use super::*;

impl AppState {
    /// Translate the active document through the consent-bound provider path.
    /// The editor text is replaced only if the originating tab and source
    /// revision still match after the response returns.
    pub fn translate_active(&self) {
        if self.translation_busy.get() {
            return;
        }
        let Some(tab) = self.active_tab() else {
            return;
        };
        let origin = ReviewOrigin {
            tab_id: tab.id,
            snapshot: SourceSnapshot::new(tab.revision.get(), 0),
        };
        let source = Document::new(Some(tab.path.clone()), tab.text.get().to_string());
        let request = TranslationRequest::prepare(&source, &Scope::Document);
        let language = self.settings.get().language;
        if request.inputs().is_empty() {
            self.notify_held(SharedString::from(
                flow_copy::S::TranslationNoText.text(language),
            ));
            return;
        }

        let settings = self.settings.get();
        let target = if settings.translate_to.trim().is_empty() {
            "zh".to_owned()
        } else {
            settings.translate_to.trim().to_owned()
        };
        let prepared = match PreparedTranslation::from_settings(&settings, &self.vault) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_translation_failure(&error);
                self.notify_error(flow_copy::translation_unavailable(language));
                return;
            }
        };
        let prepared: PreparedTranslationRequest = prepared.bind_request(request);
        let disclosure = prepared.disclosure().clone();
        let manifest = OutboundConsent {
            items: vec![OutboundItem {
                origin: OutboundOrigin::Document,
                path: Some(self.display_path(&tab.path)),
                reason: None,
                bytes: disclosure.scope().primary_content_byte_size(),
                content_leaves: true,
            }],
            stays: Vec::new(),
            disclosure,
        };
        self.translation_consent.set(Some(SharedString::from(
            crate::i18n::model_request_disclosure(language, prepared.disclosure()),
        )));
        self.translation_manifest.set(Some(manifest));
        *self.pending_translation.borrow_mut() = Some(PendingTranslation {
            prepared,
            origin,
            target,
        });
    }

    pub fn send_translation(&self) {
        let Some(pending) = self.pending_translation.borrow_mut().take() else {
            return;
        };
        let language = self.settings.get().language;
        let disclosure = pending.prepared.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match pending.prepared.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
                self.translation_consent.set(None);
                self.translation_manifest.set(None);
                self.notify_error(flow_copy::failed(
                    flow_copy::S::TranslationUnavailable,
                    language,
                    &error,
                ));
                return;
            }
        };
        let PendingTranslation {
            prepared,
            origin,
            target,
        } = pending;
        self.translation_consent.set(None);
        self.translation_manifest.set(None);
        self.translation_busy.set(true);
        self.notify_held(SharedString::from(crate::i18n::t(
            language,
            crate::i18n::Key::ModelRequestWaiting,
        )));
        let cancelled = Arc::new(AtomicBool::new(false));
        *self.translation_cancellation.borrow_mut() = Some(Arc::clone(&cancelled));
        let target_for_request = target.clone();
        let state = self.clone();
        let generation = self.translation_generation.get_untracked();
        self.spawn_task(async move {
            let result = blocking(move || {
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::wait_for_translation_start();
                prepared.execute_with(
                    authorization,
                    &target_for_request,
                    &cancelled,
                    TRANSLATION_REQUEST_TIMEOUT,
                )
            })
            .await;
            let stale = state.translation_generation.get_untracked() != generation;
            state.translation_cancellation.borrow_mut().take();
            state.translation_busy.set(false);
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::note_translation_finished();
            if stale {
                // Withdrawn while the request was out: its answer is not this
                // surface's to apply.
                return;
            }
            match result {
                Ok(Ok(translation)) => {
                    let translated = translation.text;
                    let segments = translation
                        .segments
                        .iter()
                        .filter(|segment| segment.translatable)
                        .count();
                    let Some(tab) = state
                        .tabs
                        .get()
                        .iter()
                        .find(|tab| tab.id == origin.tab_id)
                        .cloned()
                    else {
                        state.record_usage(UsageEvent::StaleResultBlocked);
                        state.notify_held(SharedString::from(crate::i18n::t(
                            language,
                            crate::i18n::Key::ModelRequestDocumentClosed,
                        )));
                        return;
                    };
                    if origin.snapshot.revision != tab.revision.get() {
                        state.record_usage(UsageEvent::StaleResultBlocked);
                        state.notify_held(SharedString::from(crate::i18n::t(
                            language,
                            crate::i18n::Key::ModelRequestDocumentChanged,
                        )));
                        return;
                    }
                    state.write_model_text(&tab, translated);
                    state.notify(flow_copy::translation_done(language, segments, &target));
                }
                Ok(Err(error)) => {
                    let translation_error = error.downcast_ref::<TranslationError>();
                    if let Some(error) = translation_error {
                        state.record_translation_failure(error);
                    } else {
                        state.record_usage(UsageEvent::ProviderFailure);
                    }
                    let hint = translation_error.and_then(flow_copy::translation_request_hint);
                    state.notify_error(flow_copy::translation_failed(language, &error, hint));
                }
                Err(error) => {
                    state.notify_error(flow_copy::translation_failed(language, &error, None));
                }
            }
        });
    }

    pub fn cancel_translation(&self) {
        self.pending_translation.borrow_mut().take();
        self.translation_consent.set(None);
        self.translation_manifest.set(None);
        self.focus_editor();
    }

    /// Withdraw a Translation whose request is already in flight: the task's
    /// generation becomes stale, so its late answer is discarded, and the
    /// notice says nothing will be applied.
    pub fn cancel_translation_in_flight(&self) {
        let Some(cancelled) = self.translation_cancellation.borrow_mut().take() else {
            return;
        };
        self.translation_generation
            .update(|generation| *generation += 1);
        cancelled.store(true, Ordering::Release);
        self.notify_at(
            StatusSurface::Editor,
            StatusKind::Info,
            flow_copy::S::CancelledNothingApplied.text(self.settings.get().language),
        );
        self.focus_editor();
    }
}
