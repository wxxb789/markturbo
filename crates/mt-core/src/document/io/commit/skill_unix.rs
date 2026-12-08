//! Unix descriptor-relative atomic commit protocol for pinned Agent Skill roots.

use std::{
    fs::File,
    path::{Path, PathBuf},
};

use super::super::skill_origin::{open_canonical_skill_directory, skill_source_changed_error};
use super::super::{
    ConcurrentCommitOutcome, FileStamp, SaveError, SkillObjectIdentity, SkillOriginRoot,
    skill_object_identity,
};
use super::{fingerprint_open_file, prepared_matches};
use crate::fs_primitives::{O_CLOEXEC, O_NOFOLLOW, O_NONBLOCK, open_at};

pub(super) struct SkillCommitPrecheck {
    destination_stamp: Option<FileStamp>,
    destination_identity: Option<SkillObjectIdentity>,
    destination_handle: Option<File>,
}

impl SkillCommitPrecheck {
    pub(super) fn existing(stamp: FileStamp, identity: SkillObjectIdentity, handle: File) -> Self {
        Self {
            destination_stamp: Some(stamp),
            destination_identity: Some(identity),
            destination_handle: Some(handle),
        }
    }

    pub(super) fn missing() -> Self {
        Self {
            destination_stamp: None,
            destination_identity: None,
            destination_handle: None,
        }
    }
}

pub(super) struct PendingSkillCommit {
    staged_name: std::ffi::OsString,
    staged_path: PathBuf,
    recovery_name: std::ffi::OsString,
    recovery_path: PathBuf,
    staged_identity: SkillObjectIdentity,
    staged_stamp: FileStamp,
    displaced_identity: Option<SkillObjectIdentity>,
    displaced_stamp: Option<FileStamp>,
}

struct SkillRecoveryLinkError {
    _error: std::io::Error,
    candidate_path: Option<PathBuf>,
}

fn cstring_skill_name(name: &std::ffi::OsStr) -> std::io::Result<std::ffi::CString> {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::CString::new(name.as_bytes())
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in Skill name"))
}

pub(super) fn skill_commit_indeterminate_paths(
    root: &SkillOriginRoot,
    staged_path: &Path,
    recovery_path: Option<&Path>,
) -> SaveError {
    let mut preserved_paths = Vec::new();
    let named_root = open_canonical_skill_directory(root.canonical_root()).ok();
    let root_was_named = named_root.as_ref().is_some_and(|opened| {
        skill_object_identity(&opened.directory)
            .ok()
            .zip(skill_object_identity(root.directory()).ok())
            .is_some_and(|(named, pinned)| named == pinned)
    });
    if root_was_named {
        for name in [
            Some(std::ffi::OsStr::new("SKILL.md")),
            (staged_path.parent() == Some(root.canonical_root()))
                .then(|| staged_path.file_name())
                .flatten(),
            recovery_path.and_then(|path| {
                (path.parent() == Some(root.canonical_root()))
                    .then(|| path.file_name())
                    .flatten()
            }),
        ]
        .into_iter()
        .flatten()
        {
            if open_skill_name_snapshot(root, name).is_ok() {
                let path = root.canonical_root().join(name);
                if !preserved_paths.contains(&path) {
                    preserved_paths.push(path);
                }
            }
        }
    }
    if root_was_named
        && !open_canonical_skill_directory(root.canonical_root()).is_ok_and(|opened| {
            skill_object_identity(&opened.directory)
                .ok()
                .zip(skill_object_identity(root.directory()).ok())
                .is_some_and(|(named, pinned)| named == pinned)
        })
    {
        preserved_paths.clear();
    }
    SaveError::ConcurrentCommit {
        preserved_paths,
        outcome: ConcurrentCommitOutcome::Indeterminate,
    }
}

pub(super) fn skill_commit_indeterminate(
    root: &SkillOriginRoot,
    pending: &PendingSkillCommit,
) -> SaveError {
    skill_commit_indeterminate_paths(root, &pending.staged_path, Some(&pending.recovery_path))
}

fn open_skill_name_snapshot(
    root: &SkillOriginRoot,
    name: &std::ffi::OsStr,
) -> std::io::Result<(File, FileStamp, SkillObjectIdentity)> {
    let mut file = open_at(root.directory(), name, O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)?;
    if !crate::fs_primitives::opened_metadata_is_regular_file(&file.metadata()?) {
        return Err(skill_source_changed_error());
    }
    let identity = skill_object_identity(&file)?;
    let stamp = fingerprint_open_file(&mut file)?;
    if skill_object_identity(&file)? != identity {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "Skill file identity changed while being fingerprinted",
        ));
    }
    Ok((file, stamp, identity))
}

fn verify_skill_name(
    root: &SkillOriginRoot,
    name: &std::ffi::OsStr,
    identity: SkillObjectIdentity,
    stamp: &FileStamp,
    bytes: Option<&[u8]>,
) -> std::io::Result<()> {
    let (_, current_stamp, current_identity) = open_skill_name_snapshot(root, name)?;
    if current_identity != identity
        || current_stamp != *stamp
        || bytes.is_some_and(|bytes| !prepared_matches(&current_stamp, bytes))
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "Skill package entry changed during commit",
        ));
    }
    Ok(())
}

fn create_skill_editor_recovery(
    root: &SkillOriginRoot,
    staged_name: &std::ffi::OsStr,
    staged_file: &File,
) -> Result<(std::ffi::OsString, PathBuf), SkillRecoveryLinkError> {
    use std::os::fd::AsRawFd as _;

    let staged_name = cstring_skill_name(staged_name).map_err(|error| SkillRecoveryLinkError {
        _error: error,
        candidate_path: None,
    })?;
    let root_fd = root.directory().as_raw_fd();
    let mut candidate_path = None;
    let recovery = tempfile::Builder::new()
        .prefix(".markturbo-editor-")
        .disable_cleanup(true)
        .make_in(root.canonical_root(), |candidate| {
            candidate_path = Some(candidate.to_path_buf());
            let name = candidate.file_name().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "temporary Skill recovery name is empty",
                )
            })?;
            let name = cstring_skill_name(name)?;
            let file = staged_file.try_clone()?;
            // Both names are single components relative to the pinned root.
            let linked = link_skill_name_raw(root_fd, staged_name.as_ptr(), name.as_ptr());
            if linked < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(file)
        })
        .map_err(|error| SkillRecoveryLinkError {
            _error: error,
            candidate_path: candidate_path.clone(),
        })?;
    let (file, temp_path) = recovery.keep().map_err(|error| SkillRecoveryLinkError {
        _error: error.error,
        candidate_path: Some(error.file.path().to_path_buf()),
    })?;
    let name = temp_path
        .file_name()
        .ok_or_else(|| SkillRecoveryLinkError {
            _error: std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "temporary Skill recovery name is empty",
            ),
            candidate_path: Some(temp_path.clone()),
        })?
        .to_os_string();
    drop(file);
    let path = root.canonical_root().join(&name);
    Ok((name, path))
}

fn link_skill_name_raw(
    root_fd: std::os::fd::RawFd,
    source: *const std::ffi::c_char,
    target: *const std::ffi::c_char,
) -> std::ffi::c_int {
    unsafe extern "C" {
        fn linkat(
            old_directory: std::ffi::c_int,
            old_path: *const std::ffi::c_char,
            new_directory: std::ffi::c_int,
            new_path: *const std::ffi::c_char,
            flags: std::ffi::c_int,
        ) -> std::ffi::c_int;
    }
    // No flags: without AT_SYMLINK_FOLLOW, linkat links a symlink itself rather
    // than its target, and both names are single components of the pinned
    // root, so there is no intermediate component to guard. Darwin's
    // AT_SYMLINK_NOFOLLOW_ANY is not accepted by linkat on macOS 15.
    // SAFETY: caller supplies live dirfd and NUL-terminated single components.
    unsafe { linkat(root_fd, source, root_fd, target, 0) }
}

#[cfg(target_os = "linux")]
fn exchange_skill_names(
    root: &SkillOriginRoot,
    source: &std::ffi::OsStr,
    target: &std::ffi::OsStr,
) -> std::io::Result<()> {
    #[cfg(test)]
    if crate::test_faults::skill_exchange_forced_unsupported() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "atomic Skill exchange was disabled for the test",
        ));
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        use std::ffi::{c_int, c_long};
        use std::os::fd::AsRawFd as _;

        unsafe extern "C" {
            fn syscall(number: c_long, ...) -> c_long;
        }
        #[cfg(target_arch = "x86_64")]
        const SYS_RENAMEAT2: c_long = 316;
        #[cfg(target_arch = "aarch64")]
        const SYS_RENAMEAT2: c_long = 276;

        let source = cstring_skill_name(source)?;
        let target = cstring_skill_name(target)?;
        // Linux renameat2 RENAME_EXCHANGE ABI flag.
        // SAFETY: root_fd is pinned and both names are NUL-terminated components.
        let result = unsafe {
            syscall(
                SYS_RENAMEAT2,
                root.directory().as_raw_fd(),
                source.as_ptr(),
                root.directory().as_raw_fd(),
                target.as_ptr(),
                2 as c_int,
            )
        };
        if result < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (root, source, target);
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "renameat2 exchange is not declared for this Linux architecture",
        ))
    }
}

#[cfg(target_os = "macos")]
fn exchange_skill_names(
    root: &SkillOriginRoot,
    source: &std::ffi::OsStr,
    target: &std::ffi::OsStr,
) -> std::io::Result<()> {
    use std::ffi::{c_char, c_int, c_uint};
    use std::os::fd::AsRawFd as _;

    #[cfg(test)]
    if crate::test_faults::skill_exchange_forced_unsupported() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "atomic Skill exchange was disabled for the test",
        ));
    }
    unsafe extern "C" {
        fn renameatx_np(
            from_directory: c_int,
            from_path: *const c_char,
            to_directory: c_int,
            to_path: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }
    let source = cstring_skill_name(source)?;
    let target = cstring_skill_name(target)?;
    // Darwin <sys/stdio.h>: RENAME_SWAP. A rename never follows the names it
    // moves, and both are single components of the pinned root, so
    // RENAME_NOFOLLOW_ANY would guard nothing (and, like the linkat flag, it
    // is a recent Darwin addition).
    const RENAME_SWAP: c_uint = 0x2;
    // SAFETY: root_fd is pinned and both names are NUL-terminated components.
    let result = unsafe {
        renameatx_np(
            root.directory().as_raw_fd(),
            source.as_ptr(),
            root.directory().as_raw_fd(),
            target.as_ptr(),
            RENAME_SWAP,
        )
    };
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn link_skill_name(
    root: &SkillOriginRoot,
    source: &std::ffi::OsStr,
    target: &std::ffi::OsStr,
) -> std::io::Result<()> {
    use std::os::fd::AsRawFd as _;
    let source = cstring_skill_name(source)?;
    let target = cstring_skill_name(target)?;
    let result = link_skill_name_raw(
        root.directory().as_raw_fd(),
        source.as_ptr(),
        target.as_ptr(),
    );
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn unlink_skill_name(root: &SkillOriginRoot, name: &std::ffi::OsStr) -> std::io::Result<()> {
    use std::ffi::{c_char, c_int};
    use std::os::fd::AsRawFd as _;
    unsafe extern "C" {
        fn unlinkat(directory: c_int, path: *const c_char, flags: c_int) -> c_int;
    }
    let name = cstring_skill_name(name)?;
    // SAFETY: root is pinned and name is one NUL-terminated component.
    let result = unsafe { unlinkat(root.directory().as_raw_fd(), name.as_ptr(), 0) };
    if result < 0 {
        Err(std::io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub(super) fn finish_skill_commit(
    root: &SkillOriginRoot,
    pending: PendingSkillCommit,
    committed_stamp: &FileStamp,
    committed_identity: SkillObjectIdentity,
) -> Result<(), SaveError> {
    let verify_retained = || {
        super::verify_skill_committed_entry(root, committed_stamp, committed_identity).is_ok()
            && verify_skill_name(
                root,
                &pending.recovery_name,
                pending.staged_identity,
                &pending.staged_stamp,
                None,
            )
            .is_ok()
            && if let (Some(identity), Some(stamp)) =
                (pending.displaced_identity, pending.displaced_stamp.as_ref())
            {
                verify_skill_name(root, &pending.staged_name, identity, stamp, None).is_ok()
            } else {
                verify_skill_name(
                    root,
                    &pending.staged_name,
                    pending.staged_identity,
                    &pending.staged_stamp,
                    None,
                )
                .is_ok()
            }
    };
    if !verify_retained() {
        return Err(skill_commit_indeterminate(root, &pending));
    }
    #[cfg(test)]
    crate::test_faults::fire(
        &crate::test_faults::SKILL_BEFORE_CLEANUP,
        root.canonical_root().to_path_buf(),
    );
    if !verify_retained() {
        return Err(skill_commit_indeterminate(root, &pending));
    }
    if unlink_skill_name(root, &pending.staged_name).is_err() {
        return Err(skill_commit_indeterminate(root, &pending));
    }
    if unlink_skill_name(root, &pending.recovery_name).is_err() {
        return Err(skill_commit_indeterminate(root, &pending));
    }
    Ok(())
}

pub(super) fn commit_skill_staged_at_root(
    root: &SkillOriginRoot,
    staged_file: File,
    kept_staged_path: PathBuf,
    mut precheck: SkillCommitPrecheck,
    recreated_missing: bool,
    bytes: &[u8],
) -> Result<(FileStamp, SkillObjectIdentity, PendingSkillCommit), SaveError> {
    let staged_name = kept_staged_path
        .file_name()
        .ok_or_else(|| skill_commit_indeterminate_paths(root, &kept_staged_path, None))?
        .to_os_string();
    let staged_identity = skill_object_identity(&staged_file)
        .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, None))?;
    let (_, staged_stamp, stage_identity) = open_skill_name_snapshot(root, &staged_name)
        .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, None))?;
    if stage_identity != staged_identity || !prepared_matches(&staged_stamp, bytes) {
        return Err(skill_commit_indeterminate_paths(
            root,
            &kept_staged_path,
            None,
        ));
    }

    let (prepared_destination_stamp, prepared_destination_identity) = if recreated_missing {
        if precheck.destination_stamp.is_some() || precheck.destination_identity.is_some() {
            return Err(skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                None,
            ));
        }
        (None, None)
    } else {
        let (Some(stamp), Some(identity), Some(handle)) = (
            precheck.destination_stamp.as_ref(),
            precheck.destination_identity,
            precheck.destination_handle.as_mut(),
        ) else {
            return Err(skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                None,
            ));
        };
        if skill_object_identity(handle)
            .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, None))?
            != identity
            || fingerprint_open_file(handle)
                .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, None))?
                != *stamp
        {
            return Err(skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                None,
            ));
        }
        (Some(stamp.clone()), Some(identity))
    };

    let (recovery_name, recovery_path) =
        create_skill_editor_recovery(root, &staged_name, &staged_file).map_err(|error| {
            skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                error.candidate_path.as_deref(),
            )
        })?;
    verify_skill_name(
        root,
        &recovery_name,
        staged_identity,
        &staged_stamp,
        Some(bytes),
    )
    .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path)))?;

    #[cfg(test)]
    crate::test_faults::fire(
        &crate::test_faults::SKILL_BEFORE_EXCHANGE,
        (
            root.canonical_root().to_path_buf(),
            kept_staged_path.clone(),
        ),
    );

    // The staged name may have been replaced after its initial verification.
    verify_skill_name(
        root,
        &staged_name,
        staged_identity,
        &staged_stamp,
        Some(bytes),
    )
    .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path)))?;
    verify_skill_name(
        root,
        &recovery_name,
        staged_identity,
        &staged_stamp,
        Some(bytes),
    )
    .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path)))?;
    if let (Some(expected_stamp), Some(expected_identity), Some(destination)) = (
        prepared_destination_stamp.as_ref(),
        prepared_destination_identity,
        precheck.destination_handle.as_mut(),
    ) {
        if skill_object_identity(destination).map_err(SaveError::Io)? != expected_identity
            || fingerprint_open_file(destination).map_err(SaveError::Io)? != *expected_stamp
        {
            return Err(skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                Some(&recovery_path),
            ));
        }
    }

    if recreated_missing {
        if let Err(_error) = link_skill_name(root, &recovery_name, std::ffi::OsStr::new("SKILL.md"))
        {
            return Err(skill_commit_indeterminate_paths(
                root,
                &kept_staged_path,
                Some(&recovery_path),
            ));
        }
    } else if exchange_skill_names(root, &staged_name, std::ffi::OsStr::new("SKILL.md")).is_err() {
        // Never fall back to a rename-overwrite when the atomic exchange is unavailable.
        return Err(skill_commit_indeterminate_paths(
            root,
            &kept_staged_path,
            Some(&recovery_path),
        ));
    }

    verify_skill_name(
        root,
        std::ffi::OsStr::new("SKILL.md"),
        staged_identity,
        &staged_stamp,
        Some(bytes),
    )
    .map_err(|_| skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path)))?;
    if let (Some(identity), Some(stamp)) = (
        prepared_destination_identity,
        prepared_destination_stamp.as_ref(),
    ) {
        verify_skill_name(root, &staged_name, identity, stamp, None).map_err(|_| {
            skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path))
        })?;
    } else {
        verify_skill_name(
            root,
            &staged_name,
            staged_identity,
            &staged_stamp,
            Some(bytes),
        )
        .map_err(|_| {
            skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path))
        })?;
    }

    let (_, committed_stamp, committed_identity) =
        open_skill_name_snapshot(root, std::ffi::OsStr::new("SKILL.md")).map_err(|_| {
            skill_commit_indeterminate_paths(root, &kept_staged_path, Some(&recovery_path))
        })?;
    let pending = PendingSkillCommit {
        staged_name,
        staged_path: kept_staged_path,
        recovery_name,
        recovery_path,
        staged_identity,
        staged_stamp,
        displaced_identity: prepared_destination_identity,
        displaced_stamp: prepared_destination_stamp,
    };
    Ok((committed_stamp, committed_identity, pending))
}
