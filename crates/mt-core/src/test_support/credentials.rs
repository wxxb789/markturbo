//! An in-memory credential store, so no test touches the platform store.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::credentials::{CredentialError, CredentialErrorKind, Secret, SecureCredentialStore};

/// In-process [`SecureCredentialStore`] whose writes can be made to fail.
#[derive(Default)]
pub struct FakeCredentialStore {
    values: Mutex<HashMap<String, (Secret, u64)>>,
    writes: AtomicU64,
    fail_write: AtomicBool,
}

impl FakeCredentialStore {
    pub fn set_fail_write(&self, fail: bool) {
        self.fail_write.store(fail, Ordering::Relaxed);
    }

    fn values(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Secret, u64)>> {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl SecureCredentialStore for FakeCredentialStore {
    fn is_supported(&self) -> bool {
        true
    }

    fn read(&self, target: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(self.values().get(target).map(|(secret, _)| secret.clone()))
    }

    fn write(&self, target: &str, secret: &Secret) -> Result<(), CredentialError> {
        if self.fail_write.load(Ordering::Relaxed) {
            return Err(CredentialError::new(CredentialErrorKind::Write, Some(5)));
        }
        let identity = self.writes.fetch_add(1, Ordering::Relaxed) + 1;
        self.values()
            .insert(target.to_string(), (secret.clone(), identity));
        Ok(())
    }

    fn read_versioned(
        &self,
        target: &str,
    ) -> Result<Option<(Secret, Option<u64>)>, CredentialError> {
        Ok(self
            .values()
            .get(target)
            .map(|(secret, identity)| (secret.clone(), Some(*identity))))
    }

    fn delete(&self, target: &str) -> Result<(), CredentialError> {
        self.values().remove(target);
        Ok(())
    }
}
