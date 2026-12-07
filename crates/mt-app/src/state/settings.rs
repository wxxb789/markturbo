//! Settings, credentials, language, theme and the Escape layer order.

use super::*;

impl AppState {
    /// The configuration snapshot a slice prepares a request from.
    pub(super) fn settings_snapshot(&self) -> SettingsData {
        self.settings.get()
    }

    /// The credential vault the app was built over.
    pub(super) fn credential_vault(&self) -> &CredentialVault {
        &self.vault
    }

    /// Whether the Settings page is open.
    pub(super) fn settings_is_open(&self) -> bool {
        self.settings_open.get()
    }

    /// [`Self::settings_is_open`] without subscribing: for work off the
    /// render.
    pub(super) fn settings_is_open_untracked(&self) -> bool {
        self.settings_open.get_untracked()
    }

    /// Write the in-memory usage-consent flag; the caller persists it.
    pub(super) fn set_usage_metrics_flag(&self, enabled: bool) {
        self.settings
            .update(|settings| settings.usage_metrics_enabled = enabled);
    }

    /// Remember the last pane the user chose, so the next tab opens in it.
    /// The lib-test binary shares one settings dir: a pane choice must not
    /// follow the next test's state into a different pane.
    #[cfg(not(test))]
    pub(super) fn remember_document_pane(&self, pane: Pane) {
        self.settings
            .update(|settings| settings.document_pane = pane.stored());
        let _ = self.save_settings_with(&self.settings.get(), SettingsData::try_save_general);
    }

    /// Remember the sidebar's expanded state; tests keep it in memory.
    pub(super) fn remember_sidebar_expanded(&self, open: bool) {
        self.settings
            .update(|settings| settings.sidebar_expanded = open);
        // Tests observe the same setting without writing to the shared test directory.
        #[cfg(not(test))]
        let _ = self.save_settings_with(&self.settings.get(), SettingsData::try_save_general);
    }

    /// Remember one recent target as the newest; persists the change.
    pub(super) fn remember_recent_target(&self, target: RecentTarget) {
        self.settings
            .update(|settings| settings.record_recent_target(target));
        let _ = self.save_settings_with(&self.settings.get(), SettingsData::try_save_general);
    }

    /// Drop one recent target; whether it was there. Persists the change.
    pub(super) fn forget_recent_target(&self, path: &Path) -> bool {
        let mut settings = self.settings.get();
        if !settings.remove_recent_target(path) {
            return false;
        }
        self.settings.set(settings);
        let _ = self.save_settings_with(&self.settings.get(), SettingsData::try_save_general);
        true
    }

    /// Drop one recent target in memory only: the caller persists the removal
    /// when it must survive. Restoring an untitled draft drops the stale
    /// `recovered.md` row without writing `settings.toml`.
    pub(super) fn forget_recent_target_in_memory(&self, path: &Path) {
        self.settings.update(|settings| {
            settings.remove_recent_target(path);
        });
    }

    pub fn open_settings(&self) {
        self.settings_scroll_offset.set(0.0);
        self.refresh_usage_counts();
        self.close_sidebar_overlay();
        // The page covers a room that stays mounted (Goal 21's editor
        // retention): the editor under it must not keep the keyboard, or a
        // keystroke meant for the page would edit the hidden document.
        self.blur_source_editor();
        self.settings_open.set(true);
        // The rail's palette is covered along with the room: it must not eat
        // the first Escape from behind the page.
        self.close_palette();
        self.sync_undo_surface();
    }

    pub fn close_settings(&self) {
        if self.persist_settings(StatusSurface::Editor) {
            self.settings.update(|settings| {
                if !model_base_url_valid(settings) {
                    settings.model_base_url = self.settings_base_url_saved.borrow().clone();
                }
            });
            self.settings_open.set(false);
            self.sync_undo_surface();
            self.focus_editor();
        }
    }

    pub fn toggle_settings(&self) {
        if self.settings_open.get() {
            self.close_settings();
        } else {
            self.open_settings();
        }
    }

    pub fn save_settings(&self) {
        self.persist_settings(StatusSurface::Settings);
    }

    pub fn save_settings_quietly(&self) -> bool {
        let language = self.settings.get().language;
        match self.save_settings_with(&self.settings.get(), SettingsData::try_save_general) {
            Ok(_) => true,
            Err(error) => {
                log::warn!("cannot save settings: {}", error.kind());
                self.notify_at(
                    StatusSurface::Settings,
                    StatusKind::Error,
                    crate::i18n::t(language, crate::i18n::Key::SettingsSaveFailed),
                );
                false
            }
        }
    }

    fn persist_settings(&self, success_surface: StatusSurface) -> bool {
        use crate::i18n::{Key, t};
        let language = self.settings.get().language;
        let (key, kind, saved) =
            match self.save_settings_with(&self.settings.get(), SettingsData::try_save_general) {
                Ok(_) => (Key::SettingsSaved, StatusKind::Success, true),
                Err(error) => {
                    log::warn!("cannot save settings: {}", error.kind());
                    (Key::SettingsSaveFailed, StatusKind::Error, false)
                }
            };
        let surface = if saved {
            success_surface
        } else {
            StatusSurface::Settings
        };
        self.notify_at(surface, kind, t(language, key));
        saved
    }

    // The one settings write: every caller persists the sanitized snapshot,
    // so a rejected Base URL never reaches disk.
    pub(super) fn save_settings_with(
        &self,
        settings: &SettingsData,
        save: impl FnOnce(&SettingsData) -> std::io::Result<SettingsData>,
    ) -> std::io::Result<SettingsData> {
        let saved = save(&self.settings_for_persist(settings))?;
        self.remember_persisted_base_url(&saved);
        Ok(saved)
    }

    fn settings_for_persist(&self, settings: &SettingsData) -> SettingsData {
        let mut to_save = settings.clone();
        if !model_base_url_valid(settings) {
            to_save.model_base_url = self.settings_base_url_saved.borrow().clone();
        }
        to_save
    }

    fn remember_persisted_base_url(&self, saved: &SettingsData) {
        *self.settings_base_url_saved.borrow_mut() = saved.model_base_url.clone();
    }

    pub fn set_language(&self, language: Language) {
        self.settings
            .update(|settings| settings.language = language);
        // A switch is not a new outcome: the old notice would keep the old
        // language. A live Undo's text and control re-render in the new
        // language; the save stays silent rather than replacing the newest
        // message.
        self.set_settings_notice("", false);
        if self.undo_is_pending() {
            self.save_settings_quietly();
        } else {
            self.clear_status();
            self.save_settings();
        }
    }

    pub fn set_theme(&self, theme: ThemePreference) {
        self.settings.update(|settings| settings.theme = theme);
        set_color_scheme(match theme {
            ThemePreference::System => nsh_core::platform::Appearance::System,
            ThemePreference::Light => nsh_core::platform::Appearance::Light,
            ThemePreference::Dark => nsh_core::platform::Appearance::Dark,
        });
        self.save_settings();
    }

    pub fn secure_store_supported(&self) -> bool {
        self.vault.secure_store_supported()
    }

    /// Store a key for this process only. This path never writes a plaintext
    /// key.
    pub fn store_session_credential(&self, value: &str) -> Result<(), String> {
        let language = self.settings.get().language;
        let target = self.credential_target()?;
        self.vault
            .replace_session(target, value.to_owned())
            .map_err(|error| {
                log::warn!("cannot store the session credential: {error}");
                self.record_usage(UsageEvent::CredentialFailure);
                crate::i18n::t(language, crate::i18n::Key::CredentialWriteFailed).to_owned()
            })
    }

    /// Store a key in the platform's secure store. Refused where the platform
    /// provides none, rather than falling back to plaintext.
    pub fn store_persistent_credential(&self, value: &str) -> Result<(), String> {
        let language = self.settings.get().language;
        if !self.vault.secure_store_supported() {
            self.record_usage(UsageEvent::CredentialFailure);
            return Err(
                crate::i18n::t(language, crate::i18n::Key::SecureStoreUnavailable).to_owned(),
            );
        }
        let target = self.credential_target()?;
        self.vault
            .replace_persistent(&target, value.to_owned())
            .map_err(|error| {
                log::warn!("cannot store the credential: {error}");
                self.record_usage(UsageEvent::CredentialFailure);
                crate::i18n::t(language, crate::i18n::Key::CredentialWriteFailed).to_owned()
            })
    }

    /// How the configured endpoint's credential would resolve right now,
    /// without reading or returning the secret. Mirrors the resolution a model
    /// operation does: this process's session key first, then the secure store,
    /// then the provider's environment variable for an endpoint allowed to use
    /// it.
    ///
    /// The vault's only source-aware query is `resolve`, and resolving reads
    /// the platform's secure store behind a global mutex; callers that draw a
    /// status line should use [`Self::credential_status_cached`] instead.
    pub fn credential_status(&self) -> CredentialStatus {
        let settings = self.settings.get();
        let Some(provider) = mt_core::model::Provider::from_key(settings.model_provider.trim())
        else {
            return CredentialStatus::Unconfigured;
        };
        let base = (!settings.model_base_url.trim().is_empty())
            .then_some(settings.model_base_url.as_str());
        let Ok(endpoint) = mt_core::model::EndpointIdentity::parse(provider, base) else {
            return CredentialStatus::Unconfigured;
        };
        let target = endpoint.credential_target();
        let environment_allowed = endpoint.is_vendor_default()
            || settings.model_environment_key_identity == target.as_str();
        let environment_value = environment_allowed
            .then(|| std::env::var(provider.credential_environment_variable()).ok())
            .flatten();
        match self
            .vault
            .resolve(target.as_str(), environment_value, environment_allowed)
        {
            Ok(Some(resolved)) => match resolved.source() {
                mt_core::credentials::CredentialSource::Session => CredentialStatus::Session,
                mt_core::credentials::CredentialSource::Persistent => CredentialStatus::Stored,
                mt_core::credentials::CredentialSource::Environment => {
                    CredentialStatus::Environment
                }
            },
            Ok(None) => CredentialStatus::Missing,
            Err(_) => CredentialStatus::Unavailable,
        }
    }

    /// [`credential_status`](Self::credential_status), computed again only when
    /// the endpoint or the credential state changes: a status line must not
    /// read the secure store once per binding, nor on every keystroke of a
    /// field the status does not depend on.
    ///
    /// A store that could not be read is never remembered (the caller may be
    /// looking at a moment of contention), and
    /// [`forget_credential_status`](Self::forget_credential_status) drops the
    /// memo for a caller that knows the store may have changed under it.
    pub(crate) fn credential_status_cached(&self) -> CredentialStatus {
        let settings = self.settings.get();
        let key = CredentialStatusKey {
            provider: settings.model_provider.clone(),
            base_url: settings.model_base_url.clone(),
            environment_identity: settings.model_environment_key_identity.clone(),
            revision: self.settings_credential_revision.get(),
        };
        if let Some((cached, status)) = self.settings_credential_status.get()
            && cached == key
        {
            return status;
        }
        let status = self.credential_status();
        // A failure is a moment, not a state: retry it on the next read rather
        // than pin it for the life of the process.
        if status != CredentialStatus::Unavailable {
            self.settings_credential_status.set(Some((key, status)));
        }
        status
    }

    /// Drop the memoised credential status, so the next read resolves the vault
    /// again. The settings page calls this whenever it is built: the secure
    /// store can change under it (another instance storing or removing a key),
    /// and nothing in this process reports that.
    pub(crate) fn forget_credential_status(&self) {
        self.settings_credential_status.set(None);
    }

    pub fn remove_credential(&self) -> Result<(), String> {
        let target = self.credential_target()?;
        let language = self.settings.get().language;
        let captured = self.vault.resolve(&target, None, false).map_err(|error| {
            log::warn!("cannot read the credential to remove: {error}");
            self.record_usage(UsageEvent::CredentialFailure);
            crate::i18n::t(language, crate::i18n::Key::CredentialReadFailed).to_owned()
        })?;
        // A capture that failed keeps the previous Undo live; only a removal
        // that starts commits the pending Tier 2 action.
        self.commit_pending_undo();
        *self.credential_removal_pending.borrow_mut() = Some(PendingCredentialRemoval {
            target: target.clone(),
            captured,
        });
        self.vault.deactivate(&target);
        self.settings_credential_revision
            .update(|revision| *revision += 1);
        let state = self.clone();
        let reverse = {
            let state = state.clone();
            move || {
                if let Some(pending) = state.credential_removal_pending.borrow_mut().take() {
                    state.vault.reactivate(&pending.target);
                }
                state
                    .settings_credential_revision
                    .update(|revision| *revision += 1);
                Ok(())
            }
        };
        let commit = move || {
            let pending = state.credential_removal_pending.borrow_mut().take();
            let Some(pending) = pending else {
                return;
            };
            if let Some(captured) = &pending.captured
                && let Err(error) = state.vault.delete_resolved(&pending.target, captured)
            {
                log::warn!("cannot delete the credential: {error}");
                state.record_usage(UsageEvent::CredentialFailure);
                let language = state.settings.get().language;
                let notice = SharedString::from(crate::i18n::t(
                    language,
                    crate::i18n::Key::CredentialDeleteFailed,
                ));
                let surface = if state.settings_is_open_untracked() {
                    StatusSurface::Settings
                } else {
                    StatusSurface::Editor
                };
                state.notify_at(surface, StatusKind::Error, notice.clone());
                state.set_settings_notice(notice, true);
            }
            state.vault.reactivate(&pending.target);
            state
                .settings_credential_revision
                .update(|revision| *revision += 1);
        };
        self.notify_undo(
            StatusSurface::Settings,
            |language| crate::i18n::t(language, crate::i18n::Key::CredentialDeleted),
            UndoNotice {
                label: copy::undo_remove_key,
                reverse: Rc::new(reverse),
                commit: Rc::new(commit),
            },
        );
        Ok(())
    }

    fn credential_target(&self) -> Result<String, String> {
        let language = self.settings.get().language;
        let settings = self.settings.get();
        let provider = mt_core::model::Provider::from_key(settings.model_provider.trim())
            .ok_or_else(|| {
                crate::i18n::t(language, crate::i18n::Key::ChooseProviderForCredential).to_owned()
            })?;
        let base = (!settings.model_base_url.trim().is_empty())
            .then_some(settings.model_base_url.as_str());
        let endpoint = mt_core::model::EndpointIdentity::parse(provider, base).map_err(|_| {
            crate::i18n::t(language, crate::i18n::Key::CredentialEndpointInvalid).to_owned()
        })?;
        Ok(endpoint.credential_target().as_str().to_owned())
    }
}
