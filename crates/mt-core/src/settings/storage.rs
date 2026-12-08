//! Settings TOML persistence, write-intent merge rules, and configuration path
//! resolution.

use std::path::{Path, PathBuf};

use super::SettingsData;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsWriteIntent {
    General,
    EnvironmentCredentialAuthorization,
    UsageMetricsConsent,
}

#[derive(Debug)]
pub(crate) enum LegacyCredentialMigrationSaveError {
    Conflict,
    Io(std::io::Error),
}

impl SettingsData {
    /// Read the settings file, falling back to defaults.
    pub fn load() -> Self {
        settings_path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    /// Read from an explicit path. Anything unreadable or malformed yields
    /// defaults — a settings file must never be able to stop the app opening.
    pub fn load_from(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        match toml::from_str::<Self>(&text) {
            Ok(mut settings) => {
                settings.normalize_recent_targets();
                settings
            }
            Err(error) => {
                // Do not delete or rewrite it: the user may have hand-edited it
                // and a diagnostic they can act on beats silent data loss. The
                // parser error can quote source text, including a legacy key.
                let _ = error;
                log::warn!("ignoring malformed {}", path.display());
                Self::default()
            }
        }
    }

    /// Write to disk. Failures are logged, never fatal.
    pub fn save(&self) {
        let Some(path) = settings_path() else { return };
        if let Err(error) = self.try_save_to_with_intent(&path, SettingsWriteIntent::General) {
            log::warn!("cannot write {}: {error}", path.display());
        }
    }

    /// Write a complete settings snapshot to an explicit path.
    /// Available only to tests and test-support builds.
    #[cfg(any(test, feature = "test-support"))]
    pub fn save_to(&self, path: &Path) {
        if let Err(error) = self.write_to(path) {
            log::warn!("cannot write {}: {error}", path.display());
        }
    }

    /// Persist a non-security settings edit, preserving the latest on-disk
    /// credential and endpoint authorization state.
    ///
    /// This is exposed for the `mt-app` global adapter; the write intent itself
    /// remains private to this module.
    pub fn try_save_general(&self) -> std::io::Result<Self> {
        self.try_save_with_intent(SettingsWriteIntent::General)
    }

    /// Save a general edit at an explicit path, retaining newer credential
    /// and endpoint authorization fields from the on-disk snapshot.
    #[cfg(test)]
    pub(crate) fn try_save_general_to(&self, path: &Path) -> std::io::Result<Self> {
        self.try_save_to_with_intent(path, SettingsWriteIntent::General)
    }

    /// Persist an explicit environment-credential authorization change.
    ///
    /// This is exposed only so the `mt-app` adapter can persist the authorization
    /// before publishing it to observers.
    pub fn try_save_environment_credential_authorization(&self) -> std::io::Result<Self> {
        self.try_save_with_intent(SettingsWriteIntent::EnvironmentCredentialAuthorization)
    }

    /// Persist an explicit usage-counter enable/disable decision. Ordinary
    /// settings saves cannot restore stale consent after collection is disabled.
    pub fn try_save_usage_metrics_consent(&self) -> std::io::Result<Self> {
        self.try_save_with_intent(SettingsWriteIntent::UsageMetricsConsent)
    }

    /// Clear a legacy credential only if the current file still contains the
    /// verified snapshot's exact value and still identifies the verified
    /// endpoint. The write preserves every other field from the latest file.
    pub(crate) fn try_save_after_legacy_migration(
        &self,
        target: &str,
        path: &Path,
    ) -> Result<Self, LegacyCredentialMigrationSaveError> {
        let _guard = crate::process_lock::settings_write_for_path(path)
            .map_err(LegacyCredentialMigrationSaveError::Io)?;
        let latest =
            read_existing_settings(path).map_err(LegacyCredentialMigrationSaveError::Io)?;

        if self.legacy_model_api_key.is_none()
            || self.legacy_model_api_key != latest.legacy_model_api_key
            || !self.matches_model_credential_target(target)
            || !latest.matches_model_credential_target(target)
        {
            return Err(LegacyCredentialMigrationSaveError::Conflict);
        }

        let mut migrated = latest;
        migrated.legacy_model_api_key = None;
        migrated
            .write_to(path)
            .map_err(LegacyCredentialMigrationSaveError::Io)?;
        Ok(migrated)
    }

    fn matches_model_credential_target(&self, target: &str) -> bool {
        let Some(provider) = crate::model::Provider::from_key(self.model_provider.trim()) else {
            return false;
        };
        crate::model::EndpointIdentity::parse(provider, Some(&self.model_base_url))
            .is_ok_and(|endpoint| endpoint.credential_target().as_str() == target)
    }

    fn try_save_with_intent(&self, intent: SettingsWriteIntent) -> std::io::Result<Self> {
        let path = settings_path().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "settings path unavailable")
        })?;
        self.try_save_to_with_intent(&path, intent)
    }

    pub(super) fn try_save_to_with_intent(
        &self,
        path: &Path,
        intent: SettingsWriteIntent,
    ) -> std::io::Result<Self> {
        let _guard = crate::process_lock::settings_write_for_path(path)?;
        let current = read_existing_settings(path)?;
        let mut candidate = self.clone();
        candidate.legacy_model_api_key = current.legacy_model_api_key;
        if intent != SettingsWriteIntent::EnvironmentCredentialAuthorization {
            candidate.model_environment_key_identity = current.model_environment_key_identity;
        }
        if intent != SettingsWriteIntent::UsageMetricsConsent {
            candidate.usage_metrics_enabled = current.usage_metrics_enabled;
        }
        candidate.write_to(path)?;
        Ok(candidate)
    }

    pub(super) fn write_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self).map_err(|error| {
            std::io::Error::other(format!("cannot serialize settings: {error}"))
        })?;
        std::fs::write(path, text)
    }
}

fn read_existing_settings(path: &Path) -> std::io::Result<SettingsData> {
    match std::fs::read_to_string(path) {
        Ok(contents) => toml::from_str::<SettingsData>(&contents).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "existing settings are malformed",
            )
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(SettingsData::default()),
        Err(error) => Err(error),
    }
}

/// Where settings live.
///
/// `$MARKTURBO_CONFIG_DIR` first so a test or a portable install can redirect
/// it. Otherwise the platform's own answer, via `dirs`: `%APPDATA%\\markturbo`
/// on Windows, `~/Library/Application Support/markturbo` on macOS,
/// `$XDG_CONFIG_HOME/markturbo` (or `~/.config/markturbo`) elsewhere.
///
/// The macOS path deliberately uses its native application-support location;
/// macOS is not an XDG platform.
pub fn settings_path() -> Option<PathBuf> {
    Some(config_dir()?.join("settings.toml"))
}

fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = env_path("MARKTURBO_CONFIG_DIR") {
        return Some(dir);
    }
    Some(dirs::config_dir()?.join("markturbo"))
}

/// An environment variable as a path, treating blank as unset — a variable set
/// to whitespace would otherwise produce a path at the filesystem root.
pub(super) fn env_path(var: &str) -> Option<PathBuf> {
    let value = std::env::var(var).ok()?;
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}
