//! Windows `ReplaceFileW` atomic replacement, rollback, and verified backup cleanup.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use super::super::{ConcurrentCommitOutcome, FileStamp, SaveError, file_object_id};
use super::{existing_paths, extend_existing_paths, prepared_matches, verify_prepared_destination};

pub(super) fn commit(
    path: &Path,
    temp: tempfile::NamedTempFile,
    expected: Option<&FileStamp>,
    recreated_missing: bool,
    bytes: &[u8],
) -> Result<FileStamp, SaveError> {
    if recreated_missing {
        return temp
            .persist_noclobber(path)
            .map_err(|error| {
                if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                    SaveError::Conflict
                } else {
                    SaveError::Io(error.error)
                }
            })
            .and_then(|persisted| {
                drop(persisted);
                verify_prepared_destination(path, bytes)
            });
    }

    let expected = expected.expect("existing saves have an approved fingerprint");
    let (file, replacement) = temp.keep().map_err(|error| SaveError::Io(error.error))?;
    drop(file);
    let backup = match reserve_sibling_path(path, ".markturbo-backup-") {
        Ok(backup) => backup,
        Err(reservation) => {
            let mut preserved_paths = reservation.preserved_paths;
            extend_existing_paths(&mut preserved_paths, [path, &replacement]);
            return Err(SaveError::ConcurrentCommit {
                preserved_paths,
                outcome: ConcurrentCommitOutcome::Indeterminate,
            });
        }
    };

    if replace_file(path, &replacement, &backup).is_err() {
        // `ReplaceFileW` reports an error but does not expose a transaction
        // result, so do not delete the prepared bytes or assert which file won.
        return Err(SaveError::ConcurrentCommit {
            preserved_paths: existing_paths([path, &replacement, &backup]),
            outcome: ConcurrentCommitOutcome::Indeterminate,
        });
    }

    let destination = FileStamp::of(path).ok();
    let backup_stamp = FileStamp::of(&backup).ok();
    if let (Some(destination), Some(backup_stamp)) = (&destination, &backup_stamp)
        && backup_stamp == expected
        && prepared_matches(destination, bytes)
    {
        remove_verified_backup(&backup, expected).map_err(|_| SaveError::ConcurrentCommit {
            preserved_paths: vec![backup],
            outcome: ConcurrentCommitOutcome::Indeterminate,
        })?;
        return Ok(destination.clone());
    }

    rollback_after_unverified_replace(path, &backup, bytes)
}

struct ReservationError {
    preserved_paths: Vec<PathBuf>,
}

fn reserve_sibling_path(path: &Path, prefix: &str) -> Result<PathBuf, ReservationError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let temporary = tempfile::Builder::new()
        .prefix(prefix)
        .tempfile_in(dir)
        .map_err(|_| ReservationError {
            preserved_paths: Vec::new(),
        })?;
    let (file, reserved) = match temporary.keep() {
        Ok(reserved) => reserved,
        Err(error) => {
            let (file, mut temporary_path) = error.file.into_parts();
            drop(file);
            let retained = temporary_path.to_path_buf();
            temporary_path.disable_cleanup(true);
            drop(temporary_path);
            return Err(ReservationError {
                preserved_paths: existing_paths([&retained]),
            });
        }
    };
    drop(file);
    #[cfg(test)]
    let reservation_check = crate::test_faults::fire_with(
        &crate::test_faults::SAVE_RESERVATION,
        reserved.clone(),
        Ok(()),
    );
    #[cfg(not(test))]
    let reservation_check: std::io::Result<()> = Ok(());
    if reservation_check
        .and_then(|_| std::fs::remove_file(&reserved))
        .is_err()
    {
        return Err(ReservationError {
            preserved_paths: existing_paths([&reserved]),
        });
    }
    Ok(reserved)
}

fn replace_file(destination: &Path, replacement: &Path, backup: &Path) -> std::io::Result<()> {
    use std::{iter, os::windows::ffi::OsStrExt};
    use windows::{
        Win32::Storage::FileSystem::{REPLACEFILE_WRITE_THROUGH, ReplaceFileW},
        core::PCWSTR,
    };

    let wide = |path: &Path| -> Vec<u16> {
        path.as_os_str()
            .encode_wide()
            .chain(iter::once(0))
            .collect()
    };
    let destination = wide(destination);
    let replacement = wide(replacement);
    let backup = wide(backup);
    // SAFETY: all paths are NUL-terminated UTF-16 buffers that remain live for
    // this call. `ReplaceFileW` performs one filesystem replacement.
    unsafe {
        ReplaceFileW(
            PCWSTR(destination.as_ptr()),
            PCWSTR(replacement.as_ptr()),
            PCWSTR(backup.as_ptr()),
            REPLACEFILE_WRITE_THROUGH,
            None,
            None,
        )
    }
    .map_err(std::io::Error::other)
}

fn rollback_after_unverified_replace(
    destination: &Path,
    backup: &Path,
    bytes: &[u8],
) -> Result<FileStamp, SaveError> {
    let destination_stamp = FileStamp::of(destination).ok();
    let backup_stamp = FileStamp::of(backup).ok();
    if !destination_stamp.is_some_and(|stamp| prepared_matches(&stamp, bytes)) {
        return Err(SaveError::ConcurrentCommit {
            preserved_paths: existing_paths([destination, backup]),
            outcome: ConcurrentCommitOutcome::Indeterminate,
        });
    }
    let Some(backup_stamp) = backup_stamp else {
        return Err(SaveError::ConcurrentCommit {
            preserved_paths: existing_paths([destination, backup]),
            outcome: ConcurrentCommitOutcome::Indeterminate,
        });
    };

    let rollback = match reserve_sibling_path(destination, ".markturbo-rollback-") {
        Ok(rollback) => rollback,
        Err(reservation) => {
            let mut preserved_paths = reservation.preserved_paths;
            extend_existing_paths(&mut preserved_paths, [destination, backup]);
            return Err(SaveError::ConcurrentCommit {
                preserved_paths,
                outcome: ConcurrentCommitOutcome::Indeterminate,
            });
        }
    };
    if replace_file(destination, backup, &rollback).is_ok()
        && FileStamp::of(destination).is_ok_and(|stamp| stamp == backup_stamp)
        && FileStamp::of(&rollback).is_ok_and(|stamp| prepared_matches(&stamp, bytes))
    {
        return Err(SaveError::ConcurrentCommit {
            preserved_paths: vec![rollback],
            outcome: ConcurrentCommitOutcome::ExternalVersionRestored,
        });
    }

    Err(SaveError::ConcurrentCommit {
        preserved_paths: existing_paths([destination, backup, &rollback]),
        outcome: ConcurrentCommitOutcome::Indeterminate,
    })
}

fn remove_verified_backup(path: &Path, expected: &FileStamp) -> Result<(), std::io::Error> {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            DELETE, FILE_DISPOSITION_INFO, FILE_GENERIC_READ, FILE_SHARE_READ, FileDispositionInfo,
            SetFileInformationByHandle,
        },
    };

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .access_mode((FILE_GENERIC_READ | DELETE).0)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)?;
    let metadata = file.metadata()?;
    let object_id = file_object_id(&file)?;
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.read_to_end(&mut bytes)?;
    if FileStamp::from_bytes(&metadata, &bytes, object_id) != *expected {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "backup changed before cleanup",
        ));
    }

    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: `file` owns a DELETE-capable handle. The structure is initialized
    // and lives for the call, which marks this verified object for deletion.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            (&raw const disposition).cast(),
            u32::try_from(std::mem::size_of::<FILE_DISPOSITION_INFO>())
                .expect("FILE_DISPOSITION_INFO fits u32"),
        )
    }
    .map_err(std::io::Error::other)
}
