//! Status line, usage notices and undo holds: what the app says happened, where it
//! says it, and how long the Undo stays live.

use super::*;

/// One classifier for every model-call failure the app records: the kind
/// comes from the error itself, so Review, Revision and Translation cannot
/// drift apart here.
pub(super) fn model_failure_event(error: &(impl ModelCallFailure + ?Sized)) -> Option<UsageEvent> {
    match error.failure_kind() {
        Some(ModelFailureKind::Credential) => Some(UsageEvent::CredentialFailure),
        Some(ModelFailureKind::Provider) => Some(UsageEvent::ProviderFailure),
        None => None,
    }
}

impl AppState {
    pub(super) fn record_first_launch(&self) {
        if !self.usage.borrow().enabled() || FIRST_LAUNCH_CHECKED.swap(true, Ordering::Relaxed) {
            return;
        }
        match self.usage.borrow().inspect(SystemTime::now()) {
            Ok(counts) => {
                if !counts
                    .days()
                    .values()
                    .any(|day| day.events.contains_key(&UsageEventKind::FirstLaunch))
                {
                    self.record_usage(UsageEvent::FirstLaunch);
                }
            }
            Err(_) => self.usage_notice(crate::i18n::Key::UsageUnavailable),
        }
    }

    pub(super) fn record_usage(&self, event: UsageEvent) {
        if self
            .usage
            .borrow()
            .record(event, SystemTime::now())
            .is_err()
        {
            self.usage_notice(crate::i18n::Key::UsageUnavailable);
        }
        if self.settings_is_open() {
            self.refresh_usage_counts();
        }
    }

    fn usage_notice(&self, key: crate::i18n::Key) {
        self.set_settings_notice(
            crate::i18n::t(self.settings.get().language, key),
            matches!(
                key,
                crate::i18n::Key::UsageUnavailable
                    | crate::i18n::Key::UsageConsentSaveFailed
                    | crate::i18n::Key::UsageExportFailed
            ),
        );
    }

    fn clear_usage_failure_notice(&self) {
        let language = self.settings.get().language;
        if self.settings_notice_error.get_untracked()
            && self.settings_notice.get_untracked()
                == crate::i18n::t(language, crate::i18n::Key::UsageUnavailable)
        {
            self.set_settings_notice("", false);
        }
    }

    pub(crate) fn set_settings_notice(&self, message: impl Into<SharedString>, error: bool) {
        self.settings_notice_error.set(error);
        self.settings_notice.set(message.into());
    }

    /// The surface the status line currently belongs to, without
    /// subscribing: a background result must not re-render the line.
    pub(super) fn shown_status_surface(&self) -> StatusSurface {
        self.status_surface.get_untracked()
    }

    /// The newest status generation, tagged onto a held status line.
    pub(super) fn latest_status_generation(&self) -> Ticket {
        self.status_generation.latest()
    }

    /// Whether a held status line's generation is still the newest.
    pub(super) fn accepts_status_generation(&self, ticket: Ticket) -> bool {
        self.status_generation.accepts(ticket)
    }

    /// Whether an Undo hold is live.
    pub(super) fn undo_is_pending(&self) -> bool {
        self.pending_undo.borrow().is_some()
    }

    /// Clear the status text; a live Undo's control stays until its
    /// deadline.
    pub(super) fn clear_status_text(&self) {
        if self.pending_undo.borrow().is_some() {
            self.status
                .update(|message| message.text = SharedString::default());
            self.status_generation.begin();
        } else {
            self.clear_status();
        }
    }

    /// Say something the app did on the status line; it fades after a moment.
    pub fn notify(&self, message: impl Into<SharedString>) {
        self.notify_at(StatusSurface::Editor, StatusKind::Success, message);
    }

    /// Say why something did not happen (an error, a refusal) or what is
    /// still happening: the line holds it until the next message.
    pub fn notify_held(&self, message: impl Into<SharedString>) {
        self.notify_at(StatusSurface::Editor, StatusKind::Info, message);
    }

    pub(crate) fn notify_error(&self, message: impl Into<SharedString>) {
        // An error belongs to the surface the user is on: with Settings open,
        // the editor's status line is covered, so the page's line shows it.
        let surface = if self.settings_is_open() {
            StatusSurface::Settings
        } else {
            StatusSurface::Editor
        };
        self.notify_at(surface, StatusKind::Error, message);
    }

    pub(super) fn notify_review_error(&self, message: impl Into<SharedString>) {
        let surface = if self.review_surface_untracked() {
            StatusSurface::Review
        } else {
            StatusSurface::Editor
        };
        self.notify_at(surface, StatusKind::Error, message);
    }

    pub(crate) fn notify_at(
        &self,
        surface: StatusSurface,
        kind: StatusKind,
        message: impl Into<SharedString>,
    ) {
        self.publish(surface, kind, StatusMessage::plain(message));
    }

    /// A status whose trailing count changes: the count renders in the mono family.
    pub(crate) fn notify_count_at(
        &self,
        surface: StatusSurface,
        kind: StatusKind,
        text: impl Into<SharedString>,
        count: impl Into<SharedString>,
    ) {
        self.publish(surface, kind, StatusMessage::counted(text, count));
    }

    fn publish(&self, mut surface: StatusSurface, kind: StatusKind, mut message: StatusMessage) {
        self.supersede_review_wait_notice();
        // A pending Undo stays on the line until its deadline, when the slot
        // is freed or taken: the newest message keeps its own text and carries
        // the control with it. Its line is the surface the user sees, computed
        // from the UI state, never the surface the notice was first routed to
        // (contract amendment 18).
        if let Some(action) = self.pending_undo.borrow().as_ref() {
            surface = self.undo_surface();
            if message.action.is_none() {
                message.action = Some(action.clone());
            }
        }
        self.status_surface.set(surface);
        self.status_error.set(kind == StatusKind::Error);
        self.status_held.set(kind != StatusKind::Success);
        self.status_generation.begin();
        self.status.set(message);
    }

    /// Where a live Undo renders: Settings when it is open, otherwise the
    /// Review line while its panel is open, otherwise the editor's
    /// (contract amendment 18). The UI state decides, not the notice.
    fn undo_surface(&self) -> StatusSurface {
        if self.settings_is_open_untracked() {
            StatusSurface::Settings
        } else if self.review_surface_untracked() {
            StatusSurface::Review
        } else {
            StatusSurface::Editor
        }
    }

    /// Move a live Undo to the surface the user now sees, when a surface was
    /// opened or closed without a new notice. The hold's deadline must stay
    /// reachable until it fires; lanes that open Settings or the Review
    /// panel call this with their transition.
    pub(crate) fn sync_undo_surface(&self) {
        if self.pending_undo.borrow().is_some() {
            self.status_surface.set(self.undo_surface());
        }
    }

    /// Clear the status line; a live Undo stays on it until its deadline.
    pub(crate) fn clear_status(&self) {
        if self.pending_undo.borrow().is_some() {
            return;
        }
        self.status.set(StatusMessage::default());
    }

    pub(crate) fn notify_undo(
        &self,
        surface: StatusSurface,
        text: fn(Language) -> &'static str,
        action: UndoNotice,
    ) {
        self.commit_pending_undo();
        let ticket = self.undo_generation.begin();
        self.pending_undo.borrow_mut().replace(action.clone());
        let language = self.settings.get().language;
        self.publish(
            surface,
            StatusKind::Info,
            StatusMessage::undoable(text, language, action),
        );
        let state = self.clone();
        self.spawn_task(async move {
            timer(Duration::from_millis(crate::ui::motion::UNDO_HOLD_MS)).await;
            if state.undo_generation.accepts(ticket) {
                state.commit_pending_undo();
            }
        });
    }

    pub(crate) fn undo_last(&self) {
        let action = self.pending_undo.borrow_mut().take();
        let Some(action) = action else {
            return;
        };
        match (action.reverse)() {
            Ok(()) => {
                self.undo_generation.supersede();
                let language = self.settings.get().language;
                let surface = self.undo_surface();
                self.publish(
                    surface,
                    StatusKind::Success,
                    StatusMessage::plain(crate::i18n::t(language, crate::i18n::Key::ActionUndone)),
                );
            }
            Err(notice) => {
                // The action stays in the slot so the user can retry, and the
                // untouched generation keeps its expiry timer alive.
                self.pending_undo.borrow_mut().replace(action);
                let surface = self.undo_surface();
                self.publish(surface, StatusKind::Error, StatusMessage::plain(notice));
            }
        }
    }

    pub(super) fn commit_pending_undo(&self) {
        self.undo_generation.supersede();
        let Some(action) = self.pending_undo.borrow_mut().take() else {
            return;
        };
        (action.commit)();
        // The commit may itself publish a failure notice: read the line after
        // it ran, and only a still-shown Undo result ends with its hold.
        let shown = self.status.get_untracked();
        if shown.text_fn.is_some() {
            self.status.set(StatusMessage::default());
            self.status_generation.begin();
        } else if shown.action.is_some() {
            self.status.update(|message| message.action = None);
            self.status_generation.begin();
        }
        if self.review_wait_notice_up() && !self.review_busy_elsewhere() {
            self.clear_review_wait_notice();
        }
    }

    /// `Opened plan.md`: a done message naming its file or folder, never the
    /// path it sits in.
    pub(super) fn notify_named(&self, key: crate::i18n::Key, path: &Path) {
        let language = self.settings.get().language;
        self.notify(format!(
            "{} {}",
            crate::i18n::t(language, key),
            crate::i18n::file_name(path)
        ));
    }

    /// `Save failed: <reason>`, localized, the error in its Display form.
    pub(crate) fn notify_failure(&self, key: crate::i18n::Key, error: &dyn std::fmt::Display) {
        let language = self.settings.get().language;
        let label = crate::i18n::t(language, key);
        self.notify_error(match language {
            Language::English => format!("{label}: {error}"),
            Language::Chinese => format!("{label}：{error}"),
        });
    }

    pub(super) fn refresh_usage_counts(&self) {
        match self.usage.borrow().inspect(SystemTime::now()) {
            Ok(counts) => self.usage_counts.set(counts),
            Err(_) => self.usage_notice(crate::i18n::Key::UsageUnavailable),
        }
    }

    pub fn set_usage_enabled(&self, enabled: bool) {
        let mut settings = self.settings_snapshot();
        settings.usage_metrics_enabled = enabled;
        // A failed persistence attempt must never leave collection running
        // after a user asks to disable it, or enable it without durable consent.
        self.usage.borrow_mut().set_enabled(false);
        self.set_usage_metrics_flag(false);
        match self.save_settings_with(&settings, SettingsData::try_save_usage_metrics_consent) {
            Ok(saved) => {
                self.usage
                    .borrow_mut()
                    .set_enabled(saved.usage_metrics_enabled);
                // The saved copy carries the fallback Base URL. What is on
                // screen stays the user's edit with its validation error.
                self.set_usage_metrics_flag(saved.usage_metrics_enabled);
                self.usage_notice(crate::i18n::Key::UsageConsentSaved);
            }
            Err(_) => self.usage_notice(crate::i18n::Key::UsageConsentSaveFailed),
        }
        self.refresh_usage_counts();
    }

    pub fn inspect_usage(&self) {
        self.refresh_usage_counts();
        self.usage_inspection_open
            .set(!self.usage_inspection_open.get());
    }

    pub fn clear_usage(&self) {
        let captured = match self.usage.borrow().clear() {
            Ok(captured) => captured,
            Err(_) => {
                // The store was not cleared, so there is nothing to undo and
                // any previous pending Undo stays live.
                self.usage_notice(crate::i18n::Key::UsageUnavailable);
                return;
            }
        };
        self.refresh_usage_counts();
        let state = self.clone();
        let reverse = {
            let usage = Rc::clone(&self.usage);
            move || {
                let outcome = usage.borrow().restore(&captured, SystemTime::now());
                match &outcome {
                    Ok(()) => state.clear_usage_failure_notice(),
                    Err(error) => {
                        log::warn!("cannot restore usage counts: {error}");
                        state.usage_notice(crate::i18n::Key::UsageUnavailable);
                    }
                }
                state.refresh_usage_counts();
                outcome.map_err(|_| {
                    let language = state.settings.get().language;
                    SharedString::from(crate::i18n::t(language, crate::i18n::Key::UsageUnavailable))
                })
            }
        };
        let commit = move || {
            // Clear commits at press: expiry keeps the events recorded since
            // and drops the captured counts.
        };
        self.notify_undo(
            StatusSurface::Settings,
            |language| crate::i18n::t(language, crate::i18n::Key::UsageCleared),
            UndoNotice {
                label: copy::undo_clear_counts,
                reverse: Rc::new(reverse),
                commit: Rc::new(commit),
            },
        );
    }

    pub fn export_usage(&self) {
        let state = self.clone();
        let language = self.settings.get().language;
        self.spawn_task(async move {
            let picked = state
                .pick_with_focus(
                    file_dialog()
                        .title(crate::i18n::t(language, crate::i18n::Key::UsageExport))
                        .file_name(crate::i18n::t(
                            language,
                            crate::i18n::Key::UsageExportFileName,
                        ))
                        .filter(nsh_core::file_dialog::FileFilter::new(
                            crate::i18n::t(language, crate::i18n::Key::UsageExportFormat),
                            ["json"],
                        ))
                        .save_file(),
                )
                .await;
            match picked {
                Ok(Some(path)) => {
                    let result = state.usage.borrow().export_to(&path, SystemTime::now());
                    state.usage_notice(if result.is_ok() {
                        crate::i18n::Key::UsageExported
                    } else {
                        crate::i18n::Key::UsageExportFailed
                    });
                }
                Ok(None) => {}
                Err(_) => state.usage_notice(crate::i18n::Key::UsageExportFailed),
            }
        });
    }

    pub(super) fn record_model_failure(&self, error: &(impl ModelCallFailure + ?Sized)) {
        if let Some(event) = model_failure_event(error) {
            self.record_usage(event);
        }
    }
}
