//! Staged, synced, then persisted replacement of small state files.
//!
//! Writing a state file in place can be observed torn: `settings.toml` holds
//! consent and credential authorization, and a torn file loads as defaults
//! while every later save fails as malformed. One sibling temporary, an
//! fsync, and an atomic publish make the replacement all-or-nothing, and
//! dropping the stage removes it when any step fails. A link at the
//! destination is followed, so a shared target is updated under its own
//! access control and the link stays.
//!
//! Only the settings write stages with the destination's own access from the
//! first byte: it is the one file whose previous contents carry credentials
//! that must not be readable through a wider temporary.
//!
//! Callers keep their own staging prefixes and error surfaces. The document
//! commit protocol in [`crate::document::io::commit`] stays separate: it
//! races external writers and works through recovery links, which this module
//! deliberately does not.

use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// A replacement staged next to its destination, removed on drop unless it is
/// published.
pub(crate) struct StagedFile {
    temp: tempfile::NamedTempFile,
}

impl StagedFile {
    /// Stage an empty file in `parent` under `prefix` and `suffix`.
    pub(crate) fn create_in(parent: &Path, prefix: &str, suffix: &str) -> io::Result<Self> {
        let temp = tempfile::Builder::new()
            .prefix(prefix)
            .suffix(suffix)
            .tempfile_in(parent)?;
        Ok(Self { temp })
    }

    /// Stage an empty file beside `destination` that carries the destination's
    /// access from creation. Only the settings write stages this way.
    #[cfg(not(target_os = "windows"))]
    pub(crate) fn create_for(destination: &Path, prefix: &str, suffix: &str) -> io::Result<Self> {
        let staged = Self::create_in(parent_directory(destination), prefix, suffix)?;
        copy_access_of_existing(destination, staged.temp.path())?;
        Ok(staged)
    }

    /// Stage an empty file beside `destination` whose security descriptor is
    /// the destination's own at the `CreateFileW` call.
    #[cfg(target_os = "windows")]
    pub(crate) fn create_for(destination: &Path, prefix: &str, suffix: &str) -> io::Result<Self> {
        create_for_windows(destination, prefix, suffix)
    }

    pub(crate) fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.temp.write_all(bytes)
    }

    /// The staged file, for callers that stream into it before publishing.
    #[cfg(feature = "model-transport")]
    pub(crate) fn as_file(&self) -> &File {
        self.temp.as_file()
    }

    pub(crate) fn as_file_mut(&mut self) -> &mut File {
        self.temp.as_file_mut()
    }

    /// Flush the staged bytes to the device before they are published.
    pub(crate) fn sync_all(&self) -> io::Result<()> {
        self.temp.as_file().sync_all()
    }

    /// Publish as `path`, replacing whatever entry is there.
    pub(crate) fn persist(self, path: &Path) -> io::Result<()> {
        self.persist_with_backup(path, None)
    }

    /// Publish as `path`, preserving the previous file at `backup` across a
    /// failed platform replace.
    pub(crate) fn persist_with_backup(self, path: &Path, backup: Option<&Path>) -> io::Result<()> {
        #[cfg(target_os = "windows")]
        {
            replace_on_windows(self.temp, path, backup)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = backup;
            self.temp
                .persist(path)
                .map(|_persisted| ())
                .map_err(|error| error.error)
        }
    }

    /// Publish as `path` only when nothing is there. An existing entry is left
    /// untouched and reported as `AlreadyExists`.
    pub(crate) fn persist_noclobber(self, path: &Path) -> io::Result<File> {
        self.temp
            .persist_noclobber(path)
            .map_err(|error| error.error)
    }

    /// The underlying temporary, for callers whose commit protocol owns it.
    pub(crate) fn into_tempfile(self) -> tempfile::NamedTempFile {
        self.temp
    }
}

/// Replace `path` with `bytes`: create the parent directory, stage a sibling,
/// fsync it, and publish it over `path`. When `backup` is given, a failed
/// platform replace restores from it or from the staged file before
/// returning. On failure either the previous contents stay or the replacement
/// is moved into place, and a stage that is the only copy is kept.
pub(crate) fn replace(
    path: &Path,
    backup: Option<&Path>,
    prefix: &str,
    suffix: &str,
    bytes: &[u8],
) -> io::Result<()> {
    let destination = resolve_link_destination(path)?;
    std::fs::create_dir_all(parent_directory(&destination))?;
    stage_and_publish(&destination, backup, prefix, suffix, bytes, false)
}

/// Like [`replace`], but refuse to overwrite an existing entry. The parent
/// directory must already exist: an export destination chosen by the user is
/// not a directory to create. The destination's access is never read, so a
/// looping link or a DACL that denies its own read still reports
/// `AlreadyExists`.
pub(crate) fn replace_noclobber(
    path: &Path,
    prefix: &str,
    suffix: &str,
    bytes: &[u8],
) -> io::Result<()> {
    stage_and_publish(path, None, prefix, suffix, bytes, true)
}

fn stage_and_publish(
    destination: &Path,
    backup: Option<&Path>,
    prefix: &str,
    suffix: &str,
    bytes: &[u8],
    noclobber: bool,
) -> io::Result<()> {
    let mut staged = if noclobber {
        StagedFile::create_in(parent_directory(destination), prefix, suffix)?
    } else {
        StagedFile::create_for(destination, prefix, suffix)?
    };
    #[cfg(test)]
    crate::test_faults::fire_with(
        &crate::test_faults::ATOMIC_WRITE_CREATED,
        staged.temp.path().to_path_buf(),
        Ok(()),
    )?;
    staged.write_all(bytes)?;
    #[cfg(test)]
    crate::test_faults::fire_with(
        &crate::test_faults::ATOMIC_WRITE_STAGED,
        staged.temp.path().to_path_buf(),
        Ok(()),
    )?;
    staged.sync_all()?;
    if noclobber {
        staged.persist_noclobber(destination)?;
    } else {
        staged.persist_with_backup(destination, backup)?;
    }
    Ok(())
}

/// Follow the final component's links to the entry a write should replace, so
/// a shared target is updated and the link stays. A missing target is the
/// entry to create.
fn resolve_link_destination(path: &Path) -> io::Result<PathBuf> {
    const MAX_FOLLOWED_LINKS: usize = 40;

    let mut destination = path.to_path_buf();
    for _ in 0..MAX_FOLLOWED_LINKS {
        match std::fs::symlink_metadata(&destination) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                let target = std::fs::read_link(&destination)?;
                destination = if target.is_absolute() {
                    target
                } else {
                    parent_directory(&destination).join(target)
                };
            }
            Ok(_) => return Ok(destination),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(destination),
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        "too many levels of symbolic links",
    ))
}

#[cfg(unix)]
fn copy_access_of_existing(destination: &Path, staged: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    match std::fs::metadata(destination) {
        Ok(metadata) => std::fs::set_permissions(
            staged,
            std::fs::Permissions::from_mode(metadata.permissions().mode() & 0o7777),
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(target_os = "windows")]
fn create_for_windows(destination: &Path, prefix: &str, suffix: &str) -> io::Result<StagedFile> {
    let descriptor = destination_dacl(destination)?;
    let temp = tempfile::Builder::new()
        .prefix(prefix)
        .suffix(suffix)
        .make_in(parent_directory(destination), |path| {
            create_staging_file(path, descriptor.as_deref())
        })?;
    Ok(StagedFile { temp })
}

#[cfg(target_os = "windows")]
fn destination_dacl(destination: &Path) -> io::Result<Option<Vec<u8>>> {
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, GetFileSecurityW, PSECURITY_DESCRIPTOR,
    };
    use windows::core::PCWSTR;

    let destination = wide_path(destination);
    let mut needed = 0_u32;
    unsafe {
        let _ = GetFileSecurityW(
            PCWSTR(destination.as_ptr()),
            DACL_SECURITY_INFORMATION.0,
            None,
            0,
            &mut needed,
        );
    }
    if needed == 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND.0 as i32) {
            Ok(None)
        } else {
            Err(error)
        };
    }
    let mut descriptor = vec![0_u8; needed as usize];
    unsafe {
        if !GetFileSecurityW(
            PCWSTR(destination.as_ptr()),
            DACL_SECURITY_INFORMATION.0,
            Some(PSECURITY_DESCRIPTOR(descriptor.as_mut_ptr().cast())),
            needed,
            &mut needed,
        )
        .as_bool()
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(Some(descriptor))
}

#[cfg(target_os = "windows")]
fn create_staging_file(path: &Path, descriptor: Option<&[u8]>) -> io::Result<File> {
    use std::os::windows::io::FromRawHandle;
    use windows::Win32::Security::SECURITY_ATTRIBUTES;
    use windows::Win32::Storage::FileSystem::{
        CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    };
    use windows::core::{BOOL, PCWSTR};

    // SAFETY: the descriptor buffer outlives the call, the name is
    // NUL-terminated, and the handle is owned after a success.
    let attributes = descriptor.map(|descriptor| SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.as_ptr().cast_mut().cast(),
        bInheritHandle: BOOL(0),
    });
    let path = wide_path(path);
    let handle = unsafe {
        CreateFileW(
            PCWSTR(path.as_ptr()),
            FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            attributes.as_ref().map(std::ptr::from_ref),
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    };
    match handle {
        Ok(handle) => Ok(unsafe { File::from_raw_handle(handle.0) }),
        Err(error) => Err(io::Error::from_raw_os_error(win32_error_code(
            error.code().0,
        ))),
    }
}

#[cfg(target_os = "windows")]
fn replace_on_windows(
    temp: tempfile::NamedTempFile,
    destination: &Path,
    backup: Option<&Path>,
) -> io::Result<()> {
    use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
    use windows::core::PCWSTR;

    let staged = temp.into_temp_path();
    let replaced = wide_path(destination);
    let replacement = wide_path(staged.as_ref());
    let backup_name = backup.map(wide_path);
    #[cfg(test)]
    let injected = crate::test_faults::fire_with(
        &crate::test_faults::WINDOWS_REPLACE_FILE,
        (
            destination.to_path_buf(),
            (staged.as_ref() as &Path).to_path_buf(),
        ),
        None::<i32>,
    );
    #[cfg(not(test))]
    let injected = None::<i32>;
    let outcome = match injected {
        Some(code) => Err(code),
        None => unsafe {
            ReplaceFileW(
                PCWSTR(replaced.as_ptr()),
                PCWSTR(replacement.as_ptr()),
                backup_name
                    .as_ref()
                    .map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr())),
                REPLACE_FILE_FLAGS(0),
                None,
                None,
            )
        }
        .map_err(|error| win32_error_code(error.code().0)),
    };
    match outcome {
        Ok(()) => {
            remove_backup(backup);
            Ok(())
        }
        // With a backup name, a replace that removed the original can still
        // leave it at the backup name or at the staging name; put one of them
        // back before returning so the caller's file never disappears.
        // https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew
        Err(code) => restore_after_failed_replace(staged, destination, backup, code),
    }
}

#[cfg(target_os = "windows")]
fn restore_after_failed_replace(
    mut staged: tempfile::TempPath,
    destination: &Path,
    backup: Option<&Path>,
    code: i32,
) -> io::Result<()> {
    let original_error = io::Error::from_raw_os_error(code);
    if std::fs::symlink_metadata(destination).is_ok() {
        remove_backup(backup);
        return Err(original_error);
    }
    let staged_path = (staged.as_ref() as &Path).to_path_buf();
    staged.disable_cleanup(true);
    if staged.persist(destination).is_ok() {
        remove_backup(backup);
        return Ok(());
    }
    if let Some(backup) = backup
        && std::fs::rename(backup, destination).is_ok()
    {
        let _ = std::fs::remove_file(&staged_path);
        return Err(original_error);
    }
    Err(original_error)
}

#[cfg(target_os = "windows")]
fn remove_backup(backup: Option<&Path>) {
    if let Some(backup) = backup {
        let _ = std::fs::remove_file(backup);
    }
}

#[cfg(target_os = "windows")]
fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt as _;

    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

#[cfg(target_os = "windows")]
fn win32_error_code(code: i32) -> i32 {
    let raw = code as u32;
    if raw & 0xFFFF_0000 == 0x8007_0000 {
        (raw & 0xFFFF) as i32
    } else {
        code
    }
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFIX: &str = ".markturbo-atomic-test-";

    fn staging_files(parent: &Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(parent)
            .unwrap()
            .filter_map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name();
                name.to_str()
                    .filter(|name| name.starts_with(PREFIX))
                    .map(|_| entry.path())
            })
            .collect()
    }

    #[test]
    fn replace_leaves_no_stage_and_publishes_the_complete_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "old").unwrap();

        replace(&path, None, PREFIX, ".tmp", b"new").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[test]
    fn replace_recreates_a_missing_parent_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/dir/state.toml");

        replace(&path, None, PREFIX, ".tmp", b"new").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(staging_files(path.parent().unwrap()).is_empty());
    }

    #[test]
    fn a_failed_publish_leaves_the_destination_and_no_stage() {
        // A directory cannot be replaced by a rename on any platform, so the
        // publish step fails after the bytes were staged. The stage must not
        // survive, and neither must the entry the failure was aimed at.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("occupied");
        std::fs::create_dir(&path).unwrap();

        let error = replace(&path, None, PREFIX, ".tmp", b"new").unwrap_err();

        assert_ne!(
            error.kind(),
            io::ErrorKind::NotFound,
            "the failure is the publish, not the stage"
        );
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
        assert!(path.is_dir(), "the previous entry is untouched");
    }

    #[test]
    fn replace_noclobber_keeps_an_existing_file() {
        // The settings/export no-overwrite rule: an existing file survives the
        // failed persist byte-for-byte, and the stage is removed.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept.json");
        std::fs::write(&path, "original").unwrap();

        let error = replace_noclobber(&path, PREFIX, ".tmp", b"replacement").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "original");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[test]
    fn replace_noclobber_refuses_a_dangling_link() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("missing-export.json");
        let link = dir.path().join("export.json");
        if create_file_symlink(Path::new("missing-export.json"), &link).is_err() {
            return;
        }

        let error = replace_noclobber(&link, PREFIX, ".tmp", b"new").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(!target.exists(), "the link target must not be created");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[test]
    fn replace_noclobber_refuses_a_looping_link() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.json");
        let second = dir.path().join("second.json");
        if create_file_symlink(Path::new("second.json"), &first).is_err() {
            return;
        }
        if create_file_symlink(Path::new("first.json"), &second).is_err() {
            return;
        }

        let error = replace_noclobber(&first, PREFIX, ".tmp", b"new").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[test]
    fn replace_noclobber_does_not_create_a_missing_parent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing/kept.json");

        let error = replace_noclobber(&path, PREFIX, ".tmp", b"new").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_staged_file_dropped_without_persist_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut staged =
                StagedFile::create_for(&dir.path().join("dropped.tmp"), PREFIX, ".tmp").unwrap();
            staged.write_all(b"unpublished").unwrap();
            staged.sync_all().unwrap();
            assert_eq!(staging_files(dir.path()).len(), 1);
        }
        assert!(staging_files(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn replace_keeps_the_destinations_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();

        replace(&path, None, PREFIX, ".tmp", b"new").unwrap();

        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600,
            "the destination's mode must survive the replacement"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_staged_replacement_carries_the_destinations_mode_before_the_first_byte() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();

        crate::test_faults::install(&crate::test_faults::ATOMIC_WRITE_CREATED, |staged| {
            assert_eq!(std::fs::metadata(&staged).unwrap().len(), 0);
            assert_eq!(
                std::fs::metadata(&staged).unwrap().permissions().mode() & 0o777,
                0o640,
                "the stage must carry the destination's mode"
            );
            Ok(())
        });
        replace(&path, None, PREFIX, ".tmp", b"new").unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn replace_keeps_the_destinations_own_dacl() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "old").unwrap();
        windows_dacl::set_owner_dacl(&path);
        let (before_count, before) = windows_dacl::read_dacl(&path);
        assert_eq!(
            before_count, 1,
            "the fixture has an explicit single-ACE DACL"
        );

        replace(&path, None, PREFIX, ".tmp", b"new").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(
            windows_dacl::read_dacl(&path),
            (before_count, before),
            "the destination's own DACL must survive the replacement"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_staged_replacement_carries_the_destinations_dacl_before_the_first_byte() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "old").unwrap();
        windows_dacl::set_owner_dacl(&path);
        let expected = windows_dacl::read_dacl(&path);

        crate::test_faults::install(&crate::test_faults::ATOMIC_WRITE_CREATED, move |staged| {
            assert_eq!(std::fs::metadata(&staged).unwrap().len(), 0);
            let handle = windows_dacl::open_handle(&staged);
            let observed = windows_dacl::read_dacl_from_handle(handle);
            unsafe { windows::Win32::Foundation::CloseHandle(handle) }.unwrap();
            assert_eq!(
                observed, expected,
                "the stage must carry the destination's DACL from creation"
            );
            Ok(())
        });
        replace(&path, None, PREFIX, ".tmp", b"new").unwrap();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn replace_noclobber_stages_without_reading_the_destination_access() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kept.json");
        std::fs::write(&path, "original").unwrap();
        windows_dacl::set_owner_dacl(&path);
        let destination_dacl = windows_dacl::read_dacl(&path);

        crate::test_faults::install(&crate::test_faults::ATOMIC_WRITE_CREATED, move |staged| {
            assert_ne!(
                windows_dacl::read_dacl(&staged),
                destination_dacl,
                "the no-clobber stage must not carry the destination's access"
            );
            Ok(())
        });

        let error = replace_noclobber(&path, PREFIX, ".tmp", b"replacement").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_successful_backed_replace_removes_the_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let backup = dir.path().join("settings.toml.bak");
        std::fs::write(&path, "old").unwrap();

        replace(&path, Some(&backup), PREFIX, ".tmp", b"new").unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(!backup.exists(), "the backup must not linger");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_failed_backed_replace_restores_the_previous_file_from_the_backup() {
        use windows::Win32::Foundation::ERROR_UNABLE_TO_MOVE_REPLACEMENT;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let backup = dir.path().join("settings.toml.bak");
        std::fs::write(&path, "old").unwrap();
        let backup_for_hook = backup.clone();

        crate::test_faults::install(
            &crate::test_faults::WINDOWS_REPLACE_FILE,
            move |(destination, staged)| {
                std::fs::rename(&destination, &backup_for_hook).unwrap();
                std::fs::remove_file(&staged).unwrap();
                Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT.0 as i32)
            },
        );

        let error = replace(&path, Some(&backup), PREFIX, ".tmp", b"new").unwrap_err();

        assert_eq!(
            error.raw_os_error(),
            Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT.0 as i32)
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
        assert!(!backup.exists(), "the backup is renamed back into place");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_replace_failure_that_removed_the_original_keeps_the_staged_replacement() {
        use windows::Win32::Foundation::{
            ERROR_UNABLE_TO_MOVE_REPLACEMENT, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
        };

        for code in [
            ERROR_UNABLE_TO_MOVE_REPLACEMENT.0,
            ERROR_UNABLE_TO_MOVE_REPLACEMENT_2.0,
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("settings.toml");
            std::fs::write(&path, "old").unwrap();

            crate::test_faults::install(
                &crate::test_faults::WINDOWS_REPLACE_FILE,
                move |(destination, _staged)| {
                    std::fs::remove_file(&destination).unwrap();
                    Some(code as i32)
                },
            );

            replace(&path, None, PREFIX, ".tmp", b"new").unwrap();

            assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
            assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
        }
    }

    #[test]
    fn replace_updates_a_links_target_and_keeps_the_link() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("shared.toml");
        let link = dir.path().join("state.toml");
        std::fs::write(&target, "old").unwrap();
        if create_file_symlink(Path::new("shared.toml"), &link).is_err() {
            return;
        }

        replace(&link, None, PREFIX, ".tmp", b"new").unwrap();

        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the link must stay a link"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    fn create_file_symlink(target: &Path, link: &Path) -> io::Result<()> {
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link)
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link)
        }
    }

    #[cfg(target_os = "windows")]
    mod windows_dacl {
        use std::path::Path;

        use windows::Win32::{
            Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HLOCAL, LocalFree},
            Security::{
                ACCESS_ALLOWED_ACE, ACL, ACL_REVISION, ACL_SIZE_INFORMATION, AclSizeInformation,
                AddAccessAllowedAce, DACL_SECURITY_INFORMATION, GetAclInformation,
                GetFileSecurityW, GetLengthSid, GetSecurityDescriptorDacl, GetTokenInformation,
                InitializeAcl, InitializeSecurityDescriptor, PSECURITY_DESCRIPTOR, PSID,
                SECURITY_DESCRIPTOR, SetFileSecurityW, SetSecurityDescriptorDacl, TOKEN_QUERY,
                TOKEN_USER, TokenUser,
            },
            Storage::FileSystem::{
                CreateFileW, FILE_ALL_ACCESS, FILE_ATTRIBUTE_NORMAL, FILE_READ_ATTRIBUTES,
                FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, READ_CONTROL,
            },
            System::Threading::{GetCurrentProcess, OpenProcessToken},
        };
        use windows::core::{BOOL, PCWSTR};

        fn wide(path: &Path) -> Vec<u16> {
            use std::os::windows::ffi::OsStrExt as _;
            path.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        }

        fn current_user_sid() -> Vec<u8> {
            let mut token = HANDLE::default();
            unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).unwrap() };
            let mut length = 0_u32;
            unsafe {
                let _ = GetTokenInformation(token, TokenUser, None, 0, &mut length);
            }
            let mut buffer = vec![0_u8; length as usize];
            unsafe {
                GetTokenInformation(
                    token,
                    TokenUser,
                    Some(buffer.as_mut_ptr().cast()),
                    length,
                    &mut length,
                )
                .unwrap();
                let _ = CloseHandle(token);
                let user: &TOKEN_USER = &*buffer.as_ptr().cast();
                let length = GetLengthSid(user.User.Sid) as usize;
                std::slice::from_raw_parts(user.User.Sid.0.cast::<u8>(), length).to_vec()
            }
        }

        pub(super) fn set_owner_dacl(path: &Path) {
            let sid = current_user_sid();
            let acl_length = (std::mem::size_of::<ACL>()
                + std::mem::size_of::<ACCESS_ALLOWED_ACE>()) as u32
                + sid.len() as u32
                + 16;
            let mut acl_buffer = vec![0_u8; acl_length as usize];
            let acl = acl_buffer.as_mut_ptr().cast::<ACL>();
            unsafe {
                InitializeAcl(acl, acl_length, ACL_REVISION).unwrap();
                AddAccessAllowedAce(
                    acl,
                    ACL_REVISION,
                    FILE_ALL_ACCESS.0,
                    PSID(sid.as_ptr().cast_mut().cast()),
                )
                .unwrap();
            }
            write_dacl(path, acl);
        }

        fn write_dacl(path: &Path, acl: *mut ACL) {
            let mut sd_buffer = vec![0_u8; std::mem::size_of::<SECURITY_DESCRIPTOR>() + 64];
            let wide_path = wide(path);
            unsafe {
                let descriptor = PSECURITY_DESCRIPTOR(sd_buffer.as_mut_ptr().cast());
                InitializeSecurityDescriptor(descriptor, 1).unwrap();
                SetSecurityDescriptorDacl(descriptor, true, Some(acl), false).unwrap();
                assert!(
                    SetFileSecurityW(
                        PCWSTR(wide_path.as_ptr()),
                        DACL_SECURITY_INFORMATION,
                        descriptor
                    )
                    .as_bool(),
                    "SetFileSecurityW failed: {:?}",
                    std::io::Error::last_os_error()
                );
            }
        }

        pub(super) fn open_handle(path: &Path) -> HANDLE {
            let wide_path = wide(path);
            unsafe {
                CreateFileW(
                    PCWSTR(wide_path.as_ptr()),
                    FILE_READ_ATTRIBUTES.0 | READ_CONTROL.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
                .expect("open the staged file for a DACL read")
            }
        }

        pub(super) fn read_dacl(path: &Path) -> (u32, Vec<u8>) {
            let wide_path = wide(path);
            let mut needed = 0_u32;
            unsafe {
                let _ = GetFileSecurityW(
                    PCWSTR(wide_path.as_ptr()),
                    DACL_SECURITY_INFORMATION.0,
                    None,
                    0,
                    &mut needed,
                );
            }
            assert!(needed > 0, "the file has no readable DACL");
            let mut buffer = vec![0_u8; needed as usize];
            unsafe {
                let mut written = 0_u32;
                assert!(
                    GetFileSecurityW(
                        PCWSTR(wide_path.as_ptr()),
                        DACL_SECURITY_INFORMATION.0,
                        Some(PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast())),
                        needed,
                        &mut written,
                    )
                    .as_bool(),
                    "GetFileSecurityW failed: {:?}",
                    std::io::Error::last_os_error()
                );
                let mut present = BOOL(0);
                let mut dacl = std::ptr::null_mut::<ACL>();
                let mut defaulted = BOOL(0);
                GetSecurityDescriptorDacl(
                    PSECURITY_DESCRIPTOR(buffer.as_mut_ptr().cast()),
                    &mut present,
                    &mut dacl,
                    &mut defaulted,
                )
                .unwrap();
                assert!(present.as_bool() && !dacl.is_null());
                copy_acl(dacl)
            }
        }

        pub(super) fn read_dacl_from_handle(handle: HANDLE) -> (u32, Vec<u8>) {
            use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};

            let mut dacl = std::ptr::null_mut::<ACL>();
            let mut descriptor = PSECURITY_DESCRIPTOR(std::ptr::null_mut());
            unsafe {
                assert_eq!(
                    GetSecurityInfo(
                        handle,
                        SE_FILE_OBJECT,
                        DACL_SECURITY_INFORMATION,
                        None,
                        None,
                        Some(&mut dacl),
                        None,
                        Some(&mut descriptor),
                    ),
                    ERROR_SUCCESS,
                    "GetSecurityInfo failed: {:?}",
                    std::io::Error::last_os_error()
                );
                assert!(!dacl.is_null(), "the staged file has no DACL");
                let read = copy_acl(dacl);
                let _ = LocalFree(Some(HLOCAL(descriptor.0)));
                read
            }
        }

        fn copy_acl(dacl: *mut ACL) -> (u32, Vec<u8>) {
            let mut size = ACL_SIZE_INFORMATION::default();
            unsafe {
                GetAclInformation(
                    dacl,
                    (&raw mut size).cast(),
                    std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                )
                .unwrap();
                (
                    size.AceCount,
                    std::slice::from_raw_parts(dacl.cast::<u8>(), size.AclBytesInUse as usize)
                        .to_vec(),
                )
            }
        }
    }
}
