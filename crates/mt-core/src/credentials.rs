//! Model credential storage and resolution.
//!
//! Persistent secrets live in the platform secure store. This module never
//! serializes them, places them in process arguments, or includes them in
//! diagnostics. Session credentials are held only for the life of the process.

mod migration;
mod platform;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use sha2::{Digest as _, Sha256};

use platform::PlatformCredentialStore;

pub use migration::{
    LegacyCredentialMigration, LegacyCredentialMigrationError, remove_migrated_legacy_credential,
    secure_legacy_credential,
};

/// Names one write of a session credential: two writes of the same secret
/// still get different values.
static SESSION_WRITE_IDENTITY: AtomicU64 = AtomicU64::new(1);

/// Secret bytes with deliberately redacted formatting and best-effort clearing.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Vec<u8>);

impl Secret {
    pub fn new(value: impl Into<String>) -> Result<Self, CredentialError> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return Err(CredentialError::empty());
        }
        Ok(Self(value.as_bytes().to_vec()))
    }

    #[cfg(target_os = "windows")]
    fn from_bytes(value: Vec<u8>) -> Result<Self, CredentialError> {
        std::str::from_utf8(&value).map_err(|_| CredentialError::invalid_encoding())?;
        if value.is_empty() {
            return Err(CredentialError::empty());
        }
        Ok(Self(value))
    }

    pub fn expose(&self) -> &str {
        // Construction validates UTF-8 and no method mutates the bytes.
        std::str::from_utf8(&self.0).expect("validated credential UTF-8")
    }

    #[cfg(target_os = "windows")]
    fn bytes(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("<redacted>")
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialErrorKind {
    Unavailable,
    Read,
    Write,
    Verify,
    Delete,
    InvalidEncoding,
    Empty,
}

/// A content-free credential error suitable for logs and user diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialError {
    kind: CredentialErrorKind,
    platform_code: Option<i32>,
}

impl CredentialError {
    pub(crate) fn new(kind: CredentialErrorKind, platform_code: Option<i32>) -> Self {
        Self {
            kind,
            platform_code,
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn unavailable() -> Self {
        Self::new(CredentialErrorKind::Unavailable, None)
    }

    #[cfg(target_os = "windows")]
    fn invalid_encoding() -> Self {
        Self::new(CredentialErrorKind::InvalidEncoding, None)
    }

    fn empty() -> Self {
        Self::new(CredentialErrorKind::Empty, None)
    }

    pub fn kind(&self) -> CredentialErrorKind {
        self.kind
    }
}

impl fmt::Display for CredentialError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let action = match self.kind {
            CredentialErrorKind::Unavailable => "Secure credential storage is unavailable",
            CredentialErrorKind::Read => "The secure credential could not be read",
            CredentialErrorKind::Write => "The secure credential could not be written",
            CredentialErrorKind::Verify => "The secure credential write could not be verified",
            CredentialErrorKind::Delete => "The secure credential could not be deleted",
            CredentialErrorKind::InvalidEncoding => "The secure credential is not valid UTF-8",
            CredentialErrorKind::Empty => "The credential is empty",
        };
        match self.platform_code {
            Some(code) => write!(formatter, "{action} (platform code {code})"),
            None => formatter.write_str(action),
        }
    }
}

impl std::error::Error for CredentialError {}

pub trait SecureCredentialStore: Send + Sync {
    fn is_supported(&self) -> bool;
    fn read(&self, target: &str) -> Result<Option<Secret>, CredentialError>;
    fn write(&self, target: &str, secret: &Secret) -> Result<(), CredentialError>;
    fn delete(&self, target: &str) -> Result<(), CredentialError>;

    /// `read`, with a value that changes whenever the entry for `target` is
    /// written again, even to the same bytes. `None` where the store cannot
    /// tell; a captured credential with `None` falls back to comparing the
    /// secret alone.
    fn read_versioned(
        &self,
        target: &str,
    ) -> Result<Option<(Secret, Option<u64>)>, CredentialError> {
        Ok(self.read(target)?.map(|secret| (secret, None)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSource {
    Session,
    Persistent,
    Environment,
}

pub struct ResolvedCredential {
    secret: Secret,
    source: CredentialSource,
    identity: Option<u64>,
}

impl ResolvedCredential {
    pub fn secret(&self) -> &str {
        self.secret.expose()
    }

    pub fn source(&self) -> CredentialSource {
        self.source
    }
}

impl fmt::Debug for ResolvedCredential {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolvedCredential")
            .field("secret", &self.secret)
            .field("source", &self.source)
            .finish()
    }
}

/// Secure credential access with an in-memory session override.
#[derive(Clone)]
pub struct CredentialVault {
    secure: Arc<dyn SecureCredentialStore>,
    session: Arc<Mutex<HashMap<String, (Secret, u64)>>>,
    deactivated: Arc<Mutex<HashSet<String>>>,
    #[cfg(all(any(test, feature = "test-support"), target_os = "windows"))]
    isolate_test_operations: bool,
}

impl CredentialVault {
    pub fn production() -> Self {
        Self {
            secure: Arc::new(PlatformCredentialStore),
            session: Arc::new(Mutex::new(HashMap::new())),
            deactivated: Arc::new(Mutex::new(HashSet::new())),
            #[cfg(all(any(test, feature = "test-support"), target_os = "windows"))]
            isolate_test_operations: false,
        }
    }

    pub fn with_store(secure: Arc<dyn SecureCredentialStore>) -> Self {
        Self {
            secure,
            session: Arc::new(Mutex::new(HashMap::new())),
            deactivated: Arc::new(Mutex::new(HashSet::new())),
            #[cfg(all(any(test, feature = "test-support"), target_os = "windows"))]
            isolate_test_operations: cfg!(test),
        }
    }

    /// Use a fake store shared only within this test process.
    #[cfg(feature = "test-support")]
    pub fn with_test_store(secure: Arc<dyn SecureCredentialStore>) -> Self {
        let vault = Self::with_store(secure);
        #[cfg(target_os = "windows")]
        let vault = Self {
            isolate_test_operations: true,
            ..vault
        };
        vault
    }

    /// Whether this vault uses the Windows process-local test operation lock.
    #[cfg(all(any(test, feature = "test-support"), target_os = "windows"))]
    pub fn uses_isolated_test_lock(&self) -> bool {
        self.isolate_test_operations
    }

    pub fn secure_store_supported(&self) -> bool {
        self.secure.is_supported()
    }

    /// Keep `target`'s credential out of [`resolve`](Self::resolve) until a
    /// write or [`reactivate`](Self::reactivate): a Tier 2 removal hides it
    /// while its Undo is offered. The store itself is untouched; a commit
    /// deletes exactly the captured credential.
    pub fn deactivate(&self, target: &str) {
        self.deactivated
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(target.to_owned());
    }

    /// Let `target` resolve again.
    pub fn reactivate(&self, target: &str) {
        self.deactivated
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(target);
    }

    fn is_deactivated(&self, target: &str) -> bool {
        self.deactivated
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(target)
    }

    /// Resolve the key without ever moving an environment credential to a
    /// custom endpoint unless the caller proves that exact identity was
    /// authorized.
    pub fn resolve(
        &self,
        target: &str,
        environment_value: Option<String>,
        environment_allowed: bool,
    ) -> Result<Option<ResolvedCredential>, CredentialError> {
        if self.is_deactivated(target) {
            return Ok(None);
        }
        if let Some((secret, identity)) = self
            .session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(target)
            .cloned()
        {
            return Ok(Some(ResolvedCredential {
                secret,
                source: CredentialSource::Session,
                identity: Some(identity),
            }));
        }

        let _operation = self.lock_operations()?;
        let secure_read = self.read_persistent_versioned(target);
        if let Ok(Some((secret, identity))) = secure_read {
            return Ok(Some(ResolvedCredential {
                secret,
                source: CredentialSource::Persistent,
                identity,
            }));
        }

        if environment_allowed
            && let Some(value) = environment_value
            && let Ok(secret) = Secret::new(value)
        {
            return Ok(Some(ResolvedCredential {
                secret,
                source: CredentialSource::Environment,
                identity: None,
            }));
        }

        secure_read.map(|_| None)
    }

    pub fn replace_session(
        &self,
        target: impl Into<String>,
        value: String,
    ) -> Result<(), CredentialError> {
        let secret = Secret::new(value)?;
        let identity = SESSION_WRITE_IDENTITY.fetch_add(1, Ordering::Relaxed);
        let target = target.into();
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(target.clone(), (secret, identity));
        self.reactivate(&target);
        Ok(())
    }

    /// Write, read back, and compare before reporting persistent success.
    pub fn replace_persistent(&self, target: &str, value: String) -> Result<(), CredentialError> {
        let secret = Secret::new(value)?;
        let _operation = self.lock_operations()?;
        let marker_target = Self::pending_target(target);
        let marker_present = self.secure.read(&marker_target)?.is_some();
        let previous = if marker_present {
            None
        } else {
            self.secure.read(target)?
        };
        if !marker_present {
            self.write_pending_marker(&marker_target)?;
        }
        if let Err(error) = self.secure.write(target, &secret) {
            if !marker_present {
                self.restore_and_clear_marker(target, previous.as_ref(), &marker_target);
            }
            return Err(error);
        }
        let verified = self.secure.read(target);
        if !matches!(verified.as_ref(), Ok(Some(stored)) if stored == &secret) {
            if !marker_present {
                self.restore_and_clear_marker(target, previous.as_ref(), &marker_target);
            }
            return Err(CredentialError::new(CredentialErrorKind::Verify, None));
        }
        if !self.clear_pending_marker(&marker_target) {
            return Err(CredentialError::new(CredentialErrorKind::Verify, None));
        }
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(target);
        self.reactivate(target);
        Ok(())
    }

    pub fn has_persistent(&self, target: &str) -> Result<bool, CredentialError> {
        let _operation = self.lock_operations()?;
        Ok(self.read_persistent_versioned(target)?.is_some())
    }

    pub fn delete(&self, target: &str) -> Result<(), CredentialError> {
        let _operation = self.lock_operations()?;
        if self.secure.is_supported() {
            self.secure.delete(target)?;
            self.secure.delete(&Self::pending_target(target))?;
        }
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(target);
        self.reactivate(target);
        Ok(())
    }

    /// Delete exactly the credential `resolved` names, and only while the
    /// vault still holds that same write.
    pub fn delete_resolved(
        &self,
        target: &str,
        resolved: &ResolvedCredential,
    ) -> Result<(), CredentialError> {
        let _operation = self.lock_operations()?;
        match resolved.source {
            CredentialSource::Session => {
                let mut session = self
                    .session
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                if session.get(target).is_some_and(|(secret, identity)| {
                    secret == &resolved.secret && Some(*identity) == resolved.identity
                }) {
                    session.remove(target);
                }
            }
            CredentialSource::Persistent => {
                if self.secure.is_supported()
                    && let Some((stored, identity)) = self.read_persistent_versioned(target)?
                    && stored == resolved.secret
                    && identity == resolved.identity
                {
                    self.secure.delete(target)?;
                    self.secure.delete(&Self::pending_target(target))?;
                }
            }
            CredentialSource::Environment => {}
        }
        Ok(())
    }

    fn lock_operations(&self) -> Result<crate::process_lock::Guard, CredentialError> {
        #[cfg(all(any(test, feature = "test-support"), target_os = "windows"))]
        if self.isolate_test_operations {
            let scope = Arc::as_ptr(&self.secure) as *const () as usize;
            return crate::process_lock::credential_operation_for_test(scope)
                .map_err(credential_lock_error);
        }

        crate::process_lock::credential_operation().map_err(credential_lock_error)
    }

    fn pending_target(target: &str) -> String {
        let digest = Sha256::digest(target.as_bytes());
        format!("markturbo:credential-write-pending:v1:{digest:x}")
    }

    fn read_persistent_versioned(
        &self,
        target: &str,
    ) -> Result<Option<(Secret, Option<u64>)>, CredentialError> {
        let marker_target = Self::pending_target(target);
        if self.secure.read(&marker_target)?.is_some() {
            return Err(CredentialError::new(CredentialErrorKind::Verify, None));
        }
        let stored = self.secure.read_versioned(target);
        if self.secure.read(&marker_target)?.is_some() {
            return Err(CredentialError::new(CredentialErrorKind::Verify, None));
        }
        stored
    }

    fn write_pending_marker(&self, marker_target: &str) -> Result<(), CredentialError> {
        let marker = Secret::new("pending credential write")
            .expect("the credential transaction marker is non-empty");
        self.secure.write(marker_target, &marker)?;
        if matches!(self.secure.read(marker_target), Ok(Some(stored)) if stored == marker) {
            return Ok(());
        }
        self.clear_pending_marker(marker_target);
        Err(CredentialError::new(CredentialErrorKind::Verify, None))
    }

    fn restore_and_clear_marker(
        &self,
        target: &str,
        previous: Option<&Secret>,
        marker_target: &str,
    ) {
        if self.restore_previous(target, previous) {
            self.clear_pending_marker(marker_target);
        }
    }

    fn restore_previous(&self, target: &str, previous: Option<&Secret>) -> bool {
        match previous {
            Some(previous) => self
                .secure
                .write(target, previous)
                .and_then(|_| self.secure.read(target))
                .is_ok_and(|stored| stored.as_ref() == Some(previous)),
            None => self
                .secure
                .delete(target)
                .and_then(|_| self.secure.read(target))
                .is_ok_and(|stored| stored.is_none()),
        }
    }

    fn clear_pending_marker(&self, marker_target: &str) -> bool {
        self.secure
            .delete(marker_target)
            .and_then(|_| self.secure.read(marker_target))
            .is_ok_and(|stored| stored.is_none())
    }
}

fn credential_lock_error(error: crate::process_lock::LockError) -> CredentialError {
    CredentialError::new(CredentialErrorKind::Unavailable, error.platform_code())
}
