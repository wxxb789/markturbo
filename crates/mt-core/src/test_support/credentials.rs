//! One scriptable in-memory credential store for tests.
//!
//! The platform store is never touched by a test; this fake reproduces the
//! vault-visible outcomes a platform store can produce: empty, unsupported,
//! read/write/delete failures, a read-back that returns different bytes, and a
//! write another process publishes between calls.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::credentials::{CredentialError, CredentialErrorKind, Secret, SecureCredentialStore};

#[derive(Default)]
struct Counters {
    reads: u64,
    versioned_reads: u64,
    writes: u64,
    deletes: u64,
}

/// In-process [`SecureCredentialStore`] with scriptable failures and counters.
#[derive(Default)]
pub struct FakeCredentialStore {
    unsupported: AtomicBool,
    values: Mutex<HashMap<String, Secret>>,
    generations: Mutex<HashMap<String, u64>>,
    counters: Mutex<Counters>,
    fail_read: AtomicBool,
    fail_write: AtomicBool,
    fail_delete: AtomicBool,
    corrupt_read: Mutex<Option<String>>,
    publish_pending_on_read: Mutex<Option<(String, String)>>,
}

impl FakeCredentialStore {
    /// A supported, empty, counting store.
    pub fn new() -> Self {
        Self::default()
    }

    /// A store that reports itself unsupported.
    pub fn unsupported() -> Self {
        let store = Self::default();
        store.set_supported(false);
        store
    }

    pub fn set_supported(&self, supported: bool) {
        self.unsupported.store(!supported, Ordering::Relaxed);
    }

    pub fn set_fail_read(&self, fail: bool) {
        self.fail_read.store(fail, Ordering::Relaxed);
    }

    pub fn set_fail_write(&self, fail: bool) {
        self.fail_write.store(fail, Ordering::Relaxed);
    }

    pub fn set_fail_delete(&self, fail: bool) {
        self.fail_delete.store(fail, Ordering::Relaxed);
    }

    /// Read `target` back as `different-secret` once it holds a value, so a
    /// write that must verify its read-back sees a changed value.
    pub fn corrupt_read(&self, target: impl Into<String>) {
        *self
            .corrupt_read
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(target.into());
    }

    pub fn clear_corrupt_read(&self) {
        *self
            .corrupt_read
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    /// On the next read of `target`, publish `unverified-cross-process-secret`
    /// for it plus `pending credential write` for `marker_target`, the shape
    /// of another process winning the write race.
    pub fn publish_pending_on_read(
        &self,
        target: impl Into<String>,
        marker_target: impl Into<String>,
    ) {
        *self
            .publish_pending_on_read
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) =
            Some((target.into(), marker_target.into()));
    }

    /// Preload one credential without counting a write.
    pub fn insert(&self, target: impl Into<String>, secret: &str) {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(
                target.into(),
                Secret::new(secret).expect("a valid test credential"),
            );
    }

    /// The secret currently held for `target`.
    pub fn stored(&self, target: &str) -> Option<String> {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(target)
            .map(|secret| secret.expose().to_owned())
    }

    pub fn is_empty(&self) -> bool {
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty()
    }

    pub fn reads(&self) -> u64 {
        self.counters()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .reads
    }

    pub fn versioned_reads(&self) -> u64 {
        self.counters()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .versioned_reads
    }

    pub fn writes(&self) -> u64 {
        self.counters()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .writes
    }

    pub fn deletes(&self) -> u64 {
        self.counters()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .deletes
    }

    fn counters(&self) -> &Mutex<Counters> {
        &self.counters
    }
}

impl SecureCredentialStore for FakeCredentialStore {
    fn is_supported(&self) -> bool {
        !self.unsupported.load(Ordering::Relaxed)
    }

    fn read(&self, target: &str) -> Result<Option<Secret>, CredentialError> {
        self.counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .reads += 1;
        if self.fail_read.load(Ordering::Relaxed) {
            return Err(CredentialError::new(CredentialErrorKind::Read, Some(5)));
        }
        if !self.is_supported() {
            return Err(CredentialError::new(CredentialErrorKind::Unavailable, None));
        }
        let pending = {
            let mut pending = self
                .publish_pending_on_read
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if pending
                .as_ref()
                .is_some_and(|(pending_target, _)| pending_target == target)
            {
                pending.take()
            } else {
                None
            }
        };
        if let Some((pending_target, marker_target)) = pending {
            let mut values = self
                .values
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            values.insert(
                pending_target,
                Secret::new("unverified-cross-process-secret").expect("a valid test credential"),
            );
            values.insert(
                marker_target,
                Secret::new("pending credential write").expect("a valid test credential"),
            );
        }
        let stored = self
            .values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(target)
            .cloned();
        if stored.is_some()
            && self
                .corrupt_read
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_deref()
                == Some(target)
        {
            return Ok(Some(
                Secret::new("different-secret").expect("a valid test credential"),
            ));
        }
        Ok(stored)
    }

    fn write(&self, target: &str, secret: &Secret) -> Result<(), CredentialError> {
        if self.fail_write.load(Ordering::Relaxed) {
            return Err(CredentialError::new(CredentialErrorKind::Write, Some(5)));
        }
        if !self.is_supported() {
            return Err(CredentialError::new(CredentialErrorKind::Unavailable, None));
        }
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(target.to_string(), secret.clone());
        let mut counters = self
            .counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        counters.writes += 1;
        let identity = counters.writes;
        drop(counters);
        self.generations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(target.to_string(), identity);
        Ok(())
    }

    fn read_versioned(
        &self,
        target: &str,
    ) -> Result<Option<(Secret, Option<u64>)>, CredentialError> {
        self.counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .versioned_reads += 1;
        let secret = self.read(target)?;
        let identity = self
            .generations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(target)
            .copied();
        Ok(secret.map(|secret| (secret, identity)))
    }

    fn delete(&self, target: &str) -> Result<(), CredentialError> {
        self.counters
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .deletes += 1;
        if self.fail_delete.load(Ordering::Relaxed) {
            return Err(CredentialError::new(CredentialErrorKind::Delete, Some(5)));
        }
        if !self.is_supported() {
            return Err(CredentialError::new(CredentialErrorKind::Unavailable, None));
        }
        self.values
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(target);
        self.generations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(target);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn an_empty_store_reads_none_and_counts_every_call() {
        let store = FakeCredentialStore::new();
        assert!(store.is_supported());
        assert!(store.is_empty());
        assert_eq!(store.read("target").unwrap(), None);
        store
            .write("target", &Secret::new("value").unwrap())
            .unwrap();
        assert_eq!(store.reads(), 1);
        assert_eq!(store.writes(), 1);
        let (secret, generation) = store.read_versioned("target").unwrap().unwrap();
        assert_eq!(secret.expose(), "value");
        assert_eq!(generation, Some(1));
        assert_eq!(store.versioned_reads(), 1);
        store.delete("target").unwrap();
        assert_eq!(store.deletes(), 1);
        assert!(store.is_empty());
    }

    #[test]
    fn a_failing_store_reports_the_matching_error_kind() {
        let store = FakeCredentialStore::new();
        store.set_fail_read(true);
        assert_eq!(
            store.read("target").unwrap_err().kind(),
            CredentialErrorKind::Read
        );
        store.set_fail_write(true);
        assert_eq!(
            store
                .write("target", &Secret::new("value").unwrap())
                .unwrap_err()
                .kind(),
            CredentialErrorKind::Write
        );
        store.set_fail_delete(true);
        assert_eq!(
            store.delete("target").unwrap_err().kind(),
            CredentialErrorKind::Delete
        );
    }

    #[test]
    fn an_unsupported_store_fails_every_operation_closed() {
        let store = FakeCredentialStore::unsupported();
        assert!(!store.is_supported());
        assert_eq!(
            store.read("target").unwrap_err().kind(),
            CredentialErrorKind::Unavailable
        );
        assert_eq!(
            store
                .write("target", &Secret::new("value").unwrap())
                .unwrap_err()
                .kind(),
            CredentialErrorKind::Unavailable
        );
        assert_eq!(
            store.delete("target").unwrap_err().kind(),
            CredentialErrorKind::Unavailable
        );
    }

    #[test]
    fn a_rewrite_advances_the_verified_generation() {
        let store = Arc::new(FakeCredentialStore::new());
        store.insert("target", "first");
        let (_, first) = store.read_versioned("target").unwrap().unwrap();
        store
            .write("target", &Secret::new("second").unwrap())
            .unwrap();
        let (secret, second) = store.read_versioned("target").unwrap().unwrap();
        assert_eq!(secret.expose(), "second");
        assert_ne!(first, second);
        assert_eq!(store.stored("target").as_deref(), Some("second"));
    }
}
