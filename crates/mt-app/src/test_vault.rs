use std::sync::{Arc, LazyLock};

use mt_core::credentials::CredentialVault;
use mt_core::test_support::credentials::FakeCredentialStore;

static STORE: LazyLock<Arc<FakeCredentialStore>> = LazyLock::new(Arc::default);

pub(crate) fn vault() -> CredentialVault {
    CredentialVault::with_test_store(STORE.clone())
}
