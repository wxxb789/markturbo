//! Platform secure credential store adapter.

#[cfg(target_os = "windows")]
use super::CredentialErrorKind;
use super::{CredentialError, Secret, SecureCredentialStore};

pub(super) struct PlatformCredentialStore;

#[cfg(not(target_os = "windows"))]
impl SecureCredentialStore for PlatformCredentialStore {
    fn is_supported(&self) -> bool {
        false
    }

    fn read(&self, _: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(None)
    }

    fn write(&self, _: &str, _: &Secret) -> Result<(), CredentialError> {
        Err(CredentialError::unavailable())
    }

    fn delete(&self, _: &str) -> Result<(), CredentialError> {
        Err(CredentialError::unavailable())
    }
}

#[cfg(target_os = "windows")]
impl SecureCredentialStore for PlatformCredentialStore {
    fn is_supported(&self) -> bool {
        true
    }

    fn read(&self, target: &str) -> Result<Option<Secret>, CredentialError> {
        Ok(self.read_versioned(target)?.map(|(secret, _)| secret))
    }

    fn read_versioned(
        &self,
        target: &str,
    ) -> Result<Option<(Secret, Option<u64>)>, CredentialError> {
        use std::ptr;
        use windows::Win32::Foundation::ERROR_NOT_FOUND;
        use windows::Win32::Security::Credentials::{
            CRED_TYPE_GENERIC, CREDENTIALW, CredFree, CredReadW,
        };
        use windows::core::{HRESULT, PCWSTR};

        let target = wide(target);
        let mut credential = ptr::null_mut::<CREDENTIALW>();
        let read = unsafe {
            CredReadW(
                PCWSTR(target.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
                &mut credential,
            )
        };
        if let Err(error) = read {
            if error.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) {
                return Ok(None);
            }
            return Err(CredentialError::new(
                CredentialErrorKind::Read,
                Some(error.code().0),
            ));
        }

        struct CredentialGuard(*mut CREDENTIALW);
        impl Drop for CredentialGuard {
            fn drop(&mut self) {
                unsafe { CredFree(self.0.cast()) };
            }
        }
        let guard = CredentialGuard(credential);
        let credential = unsafe { &*guard.0 };
        let identity = (u64::from(credential.LastWritten.dwHighDateTime) << 32)
            | u64::from(credential.LastWritten.dwLowDateTime);
        secret_from_credential_blob(
            credential.CredentialBlob,
            credential.CredentialBlobSize as usize,
        )
        .map(|secret| Some((secret, Some(identity))))
    }

    fn write(&self, target: &str, secret: &Secret) -> Result<(), CredentialError> {
        use windows::Win32::Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredWriteW,
        };
        use windows::core::PWSTR;

        let mut target = wide(target);
        let mut username = wide("markturbo");
        let mut blob = secret.bytes().to_vec();
        let credential = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            UserName: PWSTR(username.as_mut_ptr()),
            ..Default::default()
        };
        let result = unsafe { CredWriteW(&credential, 0) };
        blob.fill(0);
        result
            .map_err(|error| CredentialError::new(CredentialErrorKind::Write, Some(error.code().0)))
    }

    fn delete(&self, target: &str) -> Result<(), CredentialError> {
        use windows::Win32::Foundation::ERROR_NOT_FOUND;
        use windows::Win32::Security::Credentials::{CRED_TYPE_GENERIC, CredDeleteW};
        use windows::core::{HRESULT, PCWSTR};

        let target = wide(target);
        match unsafe { CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(error) if error.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0) => Ok(()),
            Err(error) => Err(CredentialError::new(
                CredentialErrorKind::Delete,
                Some(error.code().0),
            )),
        }
    }
}

#[cfg(target_os = "windows")]
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
pub(super) fn secret_from_credential_blob(
    pointer: *const u8,
    size: usize,
) -> Result<Secret, CredentialError> {
    if size == 0 {
        return Err(CredentialError::empty());
    }
    if pointer.is_null() {
        return Err(CredentialError::new(CredentialErrorKind::Read, None));
    }
    let bytes = unsafe { std::slice::from_raw_parts(pointer, size) };
    Secret::from_bytes(bytes.to_vec())
}
