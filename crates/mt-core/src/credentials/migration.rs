//! Two-phase legacy plaintext API key migration into secure credential storage.

use std::fmt;
use std::path::Path;

use crate::settings::SettingsData;

use super::{CredentialError, CredentialVault};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyCredentialMigration {
    NotPresent,
    Migrated,
}

#[derive(Debug)]
pub enum LegacyCredentialMigrationError {
    SecureStore(CredentialError),
    SettingsConflict,
    SettingsWrite(std::io::Error),
}

impl fmt::Display for LegacyCredentialMigrationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SecureStore(error) => write!(formatter, "{error}"),
            Self::SettingsConflict => formatter.write_str(
                "settings changed before the legacy credential migration could be finalized",
            ),
            Self::SettingsWrite(_) => formatter.write_str(
                "The credential was stored securely, but the plaintext settings value could not be removed",
            ),
        }
    }
}

impl std::error::Error for LegacyCredentialMigrationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::SecureStore(error) => Some(error),
            Self::SettingsConflict => None,
            Self::SettingsWrite(error) => Some(error),
        }
    }
}

/// Copy one legacy plaintext key into secure storage and verify it there.
pub fn secure_legacy_credential(
    settings: &SettingsData,
    vault: &CredentialVault,
    target: &str,
) -> Result<LegacyCredentialMigration, LegacyCredentialMigrationError> {
    let Some(legacy) = settings.legacy_model_api_key().map(str::to_owned) else {
        return Ok(LegacyCredentialMigration::NotPresent);
    };

    vault
        .replace_persistent(target, legacy)
        .map_err(LegacyCredentialMigrationError::SecureStore)?;

    Ok(LegacyCredentialMigration::Migrated)
}

/// Remove the legacy field only when the latest settings still match the
/// snapshot and endpoint whose credential was verified in secure storage.
/// Returns the persisted latest settings so callers can publish that snapshot.
pub fn remove_migrated_legacy_credential(
    verified_settings: &SettingsData,
    target: &str,
    settings_path: &Path,
) -> Result<SettingsData, LegacyCredentialMigrationError> {
    verified_settings
        .try_save_after_legacy_migration(target, settings_path)
        .map_err(|error| match error {
            crate::settings::LegacyCredentialMigrationSaveError::Conflict => {
                LegacyCredentialMigrationError::SettingsConflict
            }
            crate::settings::LegacyCredentialMigrationSaveError::Io(error) => {
                LegacyCredentialMigrationError::SettingsWrite(error)
            }
        })
}
