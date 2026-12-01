//! Production recovery-root acquisition and local-volume checks.
//!
//! The recovery root must be a real local directory: a reparse point, an UNC or
//! mapped/remote volume, or a second process holding the root lease is refused
//! before any record is opened. The directory handle and the sibling lease are
//! held for the store's lifetime, so the identity verified at acquisition is
//! the identity every write observes.

use super::*;

/// Process-lifetime ownership of the production recovery root.
///
/// The directory handle is opened without following the final reparse point
/// and denies rename/delete sharing. The independent lease file rejects a
/// second process even when it opens the same directory through another path.
#[cfg(windows)]
pub(super) struct ProductionRootGuard {
    pub(super) canonical_root: PathBuf,
    object_id: FileObjectId,
    _directory: fs::File,
    _lease: fs::File,
}

#[cfg(windows)]
impl ProductionRootGuard {
    pub(super) fn acquire(root: &Path) -> Result<Self, RecoveryError> {
        let directory = open_root_guard_handle(root)?;
        #[cfg(all(test, windows))]
        crate::test_faults::fire(&crate::test_faults::ROOT_ACQUISITION, ());
        let metadata = directory.metadata()?;
        if crate::fs_primitives::opened_metadata_is_reparse(&metadata) {
            return Err(RecoveryError::Unavailable(
                "recovery root must not be a reparse point",
            ));
        }
        let object_id = file_object_id(&directory)?.ok_or(RecoveryError::Unavailable(
            "recovery root does not provide a stable object identity",
        ))?;
        let canonical_root = fs::canonicalize(root)?;
        ensure_local_canonical_production_root(&canonical_root)?;
        let canonical_directory = open_root_guard_handle(&canonical_root)?;
        let canonical_metadata = canonical_directory.metadata()?;
        if crate::fs_primitives::opened_metadata_is_reparse(&canonical_metadata) {
            return Err(RecoveryError::Unavailable(
                "recovery root must not be a reparse point",
            ));
        }
        let canonical_object_id = file_object_id(&canonical_directory)?.ok_or(
            RecoveryError::Unavailable("recovery root does not provide a stable object identity"),
        )?;
        if canonical_object_id != object_id {
            return Err(RecoveryError::Unavailable(
                "recovery root changed while recovery was opening",
            ));
        }
        let lease = open_recovery_lease(&canonical_root)?;
        Ok(Self {
            canonical_root,
            object_id,
            _directory: directory,
            _lease: lease,
        })
    }

    pub(super) fn verify(&self) -> Result<(), RecoveryError> {
        let current = open_root_guard_handle(&self.canonical_root)?;
        let metadata = current.metadata()?;
        if crate::fs_primitives::opened_metadata_is_reparse(&metadata) {
            return Err(RecoveryError::Unavailable(
                "recovery root changed while recovery was active",
            ));
        }
        let object_id = file_object_id(&current)?.ok_or(RecoveryError::Unavailable(
            "recovery root does not provide a stable object identity",
        ))?;
        if object_id != self.object_id {
            return Err(RecoveryError::Unavailable(
                "recovery root changed while recovery was active",
            ));
        }
        Ok(())
    }
}

#[cfg(windows)]
pub(super) fn ensure_local_production_root(root: &Path) -> Result<(), RecoveryError> {
    ensure_local_drive_type(&production_volume_root(root)?)?;
    let ancestor = nearest_existing_production_ancestor(root, production_root_path_exists)?;
    ensure_local_canonical_production_root(&fs::canonicalize(ancestor)?)
}

#[cfg(windows)]
fn ensure_local_canonical_production_root(root: &Path) -> Result<(), RecoveryError> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows::{Win32::Storage::FileSystem::GetVolumePathNameW, core::PCWSTR};

    let root: Vec<u16> = root.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut volume_root = vec![0; VOLUME_PATH_BUFFER_LEN];
    unsafe { GetVolumePathNameW(PCWSTR(root.as_ptr()), &mut volume_root) }
        .map_err(|_| RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED))?;
    ensure_local_drive_type(&volume_root)
}

#[cfg(windows)]
pub(super) fn production_volume_root(root: &Path) -> Result<Vec<u16>, RecoveryError> {
    use std::path::{Component, Prefix};

    let mut components = root.components();
    let Some(Component::Prefix(prefix)) = components.next() else {
        return Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED));
    };
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED));
    }

    let volume = match prefix.kind() {
        Prefix::Disk(letter) => vec![letter as u16, b':' as u16, b'\\' as u16, 0],
        Prefix::VerbatimDisk(letter) => vec![
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
            letter as u16,
            b':' as u16,
            b'\\' as u16,
            0,
        ],
        Prefix::Verbatim(name) => volume_guid_root(name)
            .ok_or(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED))?,
        Prefix::UNC(..) | Prefix::VerbatimUNC(..) => {
            return Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED));
        }
        _ => {
            return Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED));
        }
    };
    Ok(volume)
}

#[cfg(windows)]
pub(super) fn volume_guid_root(name: &std::ffi::OsStr) -> Option<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows::core::GUID;

    const PREFIX: &[u8] = b"Volume{";
    const GUID_LEN: usize = 36;

    let name: Vec<u16> = name.encode_wide().collect();
    if name.len() != PREFIX.len() + GUID_LEN + 1
        || name.last() != Some(&(b'}' as u16))
        || !name[..PREFIX.len()]
            .iter()
            .zip(PREFIX)
            .all(|(&unit, &expected)| unit <= 0x7f && (unit as u8).eq_ignore_ascii_case(&expected))
    {
        return None;
    }

    let mut guid = [0; GUID_LEN];
    for (output, &unit) in guid
        .iter_mut()
        .zip(&name[PREFIX.len()..PREFIX.len() + GUID_LEN])
    {
        *output = u8::try_from(unit).ok()?;
    }
    GUID::try_from(std::str::from_utf8(&guid).ok()?).ok()?;

    let mut root = vec![b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    root.extend(name);
    root.extend([b'\\' as u16, 0]);
    Some(root)
}

#[cfg(windows)]
pub(super) fn production_root_path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
pub(super) fn nearest_existing_production_ancestor(
    root: &Path,
    mut path_exists: impl FnMut(&Path) -> io::Result<bool>,
) -> io::Result<PathBuf> {
    let mut candidate = root;
    loop {
        if path_exists(candidate)? {
            return Ok(candidate.to_path_buf());
        }
        candidate = candidate.parent().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "recovery root has no existing ancestor",
            )
        })?;
    }
}

#[cfg(windows)]
fn ensure_local_drive_type(root: &[u16]) -> Result<(), RecoveryError> {
    use windows::Win32::Storage::FileSystem::GetDriveTypeW;
    use windows::core::PCWSTR;

    if is_local_recovery_drive_type(unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }) {
        Ok(())
    } else {
        Err(RecoveryError::Unavailable(LOCAL_RECOVERY_ROOT_REQUIRED))
    }
}

#[cfg(windows)]
pub(super) fn is_local_recovery_drive_type(drive_type: u32) -> bool {
    use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE};

    matches!(drive_type, DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK)
}

#[cfg(windows)]
fn open_root_guard_handle(root: &Path) -> io::Result<fs::File> {
    use windows::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};

    crate::fs_primitives::open_directory_no_follow(root, (FILE_SHARE_READ | FILE_SHARE_WRITE).0)
}

#[cfg(windows)]
fn open_recovery_lease(root: &Path) -> Result<fs::File, RecoveryError> {
    use std::os::windows::fs::OpenOptionsExt as _;
    use windows::Win32::{
        Foundation::ERROR_SHARING_VIOLATION, Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
    };

    let lease = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(root.join(".markturbo-recovery.lock"))
        .map_err(|error| {
            if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32) {
                RecoveryError::Unavailable(
                    "recovery is already active in another markturbo instance",
                )
            } else {
                RecoveryError::Io(error)
            }
        })?;
    if crate::fs_primitives::opened_metadata_is_reparse(&lease.metadata()?) {
        return Err(RecoveryError::Unavailable(
            "recovery lease must not be a reparse point",
        ));
    }
    Ok(lease)
}
