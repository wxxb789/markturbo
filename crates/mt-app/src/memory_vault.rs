use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
};

use mt_core::credentials::{CredentialError, CredentialVault, Secret, SecureCredentialStore};

#[derive(Default)]
struct MemoryStore(Mutex<HashMap<String, Secret>>);

impl MemoryStore {
    fn entries(&self) -> MutexGuard<'_, HashMap<String, Secret>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SecureCredentialStore for MemoryStore {
    fn is_supported(&self) -> bool {
        true
    }

    fn read(&self, target: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(self.entries().get(target).cloned())
    }

    fn write(&self, target: &str, secret: &Secret) -> Result<(), CredentialError> {
        self.entries().insert(target.to_owned(), secret.clone());
        Ok(())
    }

    fn delete(&self, target: &str) -> Result<(), CredentialError> {
        self.entries().remove(target);
        Ok(())
    }
}

static STORE: LazyLock<Arc<MemoryStore>> = LazyLock::new(Arc::default);

pub(crate) fn vault() -> CredentialVault {
    CredentialVault::with_store(STORE.clone())
}
