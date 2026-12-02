//! The document translation request lifecycle: one request in flight app-wide,
//! results bound to their origin tab.

use super::*;

#[cfg(any(test, feature = "test-vault"))]
static SUPERSEDED_TRANSLATIONS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// How many successful translation answers were dropped because their
/// request was withdrawn while the model worked. A superseded answer writes
/// nothing, so only this tells a test that the late answer actually came
/// back; a failed one writes nothing whether or not the request was
/// withdrawn and is not counted.
#[cfg(any(test, feature = "test-vault"))]
pub fn translation_superseded() -> usize {
    SUPERSEDED_TRANSLATIONS.load(Ordering::Acquire)
}

#[cfg(any(test, feature = "test-vault"))]
pub(crate) fn note_superseded_translation() {
    SUPERSEDED_TRANSLATIONS.fetch_add(1, Ordering::Release);
}

/// A Translation prepared and disclosed, waiting for its hold-to-send.
pub(crate) struct PendingTranslation {
    prepared: PreparedTranslationRequest,
    origin: ReviewOrigin,
    target: String,
}

impl AppState {
    /// The one Translation request in flight, as the slot the request
    /// lifecycle drives.
    pub(super) fn translation_request_slot(&self) -> &RequestSlot<()> {
        &self.translation_request
    }

    /// Translate the active document through the consent-bound provider path.
    /// The editor text is replaced only if the originating tab and source
    /// revision still match after the response returns.
    pub fn translate_active(&self) {
        if self.translation_request.in_flight() {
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

        let settings = self.settings_snapshot();
        let target = if settings.translate_to.trim().is_empty() {
            "zh".to_owned()
        } else {
            settings.translate_to.trim().to_owned()
        };
        let prepared = match PreparedTranslation::from_settings(&settings, self.credential_vault())
        {
            Ok(prepared) => prepared,
            Err(error) => {
                self.record_model_failure(&error);
                self.notify_error(flow_copy::translation_unavailable(language));
                return;
            }
        };
        let prepared: PreparedTranslationRequest = prepared.bind_request(request);
        let disclosure = SharedString::from(crate::i18n::model_request_disclosure(
            language,
            prepared.disclosure(),
        ));
        let manifest =
            self.manifest_sources(|sources| sources.translation_manifest(&prepared, &tab.path));
        self.show_pending_consent(PendingConsent::translation(
            PendingTranslation {
                prepared,
                origin,
                target,
            },
            disclosure,
            manifest,
        ));
    }

    pub fn send_translation(&self) {
        let Some(pending) = self.take_pending_translation() else {
            return;
        };
        let language = self.settings.get().language;
        let disclosure = pending.prepared.disclosure().clone();
        let mut consent = ConsentCapability::from_decision(&disclosure, ConsentDecision::Approve);
        let authorization = match pending.prepared.authorize(&mut consent) {
            Ok(authorization) => authorization,
            Err(error) => {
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
        self.notify_held(SharedString::from(crate::i18n::t(
            language,
            crate::i18n::Key::ModelRequestWaiting,
        )));
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_requested = Arc::clone(&cancelled);
        let target_for_request = target.clone();
        let state = self.clone();
        let ticket = self
            .translation_request
            .begin((), Some(Arc::clone(&cancelled)));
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
            let withdrawn =
                cancel_requested.load(Ordering::Acquire) || !state.translation_request.owns(ticket);
            state.translation_request.finish(ticket);
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::note_translation_finished();
            if withdrawn {
                // Withdrawn while the request was out: its answer is not this
                // surface's to apply.
                #[cfg(any(test, feature = "test-vault"))]
                if matches!(result, Ok(Ok(_))) {
                    // Only a successful late answer is the kind a test waits
                    // on: a failed one writes nothing either way.
                    note_superseded_translation();
                }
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
                        state.record_model_failure(error);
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
        self.cancel_pending_consent_of(RequestKind::Translation);
        self.focus_editor();
    }

    /// Withdraw a Translation whose request is already in flight: set the
    /// cancellation token its task was handed, so its late answer is
    /// discarded, and the notice says nothing will be applied. The slot stays
    /// occupied until the task's own exit releases it. False when the token
    /// was already set: this Escape did nothing, so the next layer may take it.
    pub fn cancel_translation_in_flight(&self) -> bool {
        let Some(cancelled) = self.translation_request.cancel_token() else {
            return false;
        };
        if cancelled.swap(true, Ordering::AcqRel) {
            return false;
        }
        self.notify_at(
            StatusSurface::Editor,
            StatusKind::Info,
            flow_copy::S::CancelledNothingApplied.text(self.settings.get().language),
        );
        self.focus_editor();
        true
    }
}
