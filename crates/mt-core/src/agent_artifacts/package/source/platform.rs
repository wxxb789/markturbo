//! Platform-specific no-follow directory enumeration, authenticated entry
//! classification/opening, and descriptor-relative file opening for Agent
//! Skill packages.

#[cfg(windows)]
use std::fs as std_fs;
use std::fs::File;
use std::path::{Path, PathBuf};

use crate::document::io::SkillOriginRoot;
#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
use crate::fs_primitives::{
    DT_DIRECTORY, DT_REGULAR, O_CLOEXEC, O_NOFOLLOW, O_NONBLOCK, name_is_symlink_at, open_at,
};

use super::super::ReviewRequestBuildError;
use super::SkillOmissionKind;
use super::paths::validated_skill_relative_components;

pub(super) struct SkillDirectoryEntry {
    pub(super) name: std::ffi::OsString,
    #[cfg(unix)]
    inode: Option<u64>,
    #[cfg(unix)]
    kind: Option<u8>,
}

/// Authenticated OS classification of one directory entry during inventory
/// traversal, with any opened directory or file handle kept alive by the caller.
pub(super) enum OpenedSkillEntry {
    /// Entry is a dirty `SKILL.md` that may be skipped without opening.
    SkipDirtyEntrypoint,
    /// Entry is a regular directory opened and validated against reparse/inode drift.
    Directory { path: PathBuf, file: File },
    /// Entry is a regular file opened and validated against reparse/inode drift.
    File(File),
    /// Entry is a symlink or non-regular entry that must be recorded as an omission.
    Omission(SkillOmissionKind),
}

/// Open and classify one directory entry without following symbolic links or
/// reparse points, enforcing platform-specific inode/reparse/sharing invariants.
///
/// `reserve_directory` and `reserve_file` run before acquiring the corresponding
/// OS handle on Windows (and before accepting an opened handle on Unix),
/// preserving inventory entry and directory caps before opening extra handles.
#[cfg(windows)]
pub(super) fn open_and_classify_entry(
    _directory: &File,
    directory_path: &Path,
    entry: SkillDirectoryEntry,
    skip_dirty_entrypoint: bool,
    reserve_directory: impl FnOnce() -> Result<(), ReviewRequestBuildError>,
    reserve_file: impl FnOnce() -> Result<(), ReviewRequestBuildError>,
) -> Result<OpenedSkillEntry, ReviewRequestBuildError> {
    let path = directory_path.join(&entry.name);
    let metadata = match std_fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if skip_dirty_entrypoint && error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(OpenedSkillEntry::SkipDirtyEntrypoint);
        }
        Err(_) => return Err(ReviewRequestBuildError::AgentSkillReadFailed),
    };
    if crate::fs_primitives::opened_metadata_is_reparse(&metadata) {
        return Ok(OpenedSkillEntry::Omission(SkillOmissionKind::Symlink));
    }
    if metadata.is_dir() {
        if skip_dirty_entrypoint {
            return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
        }
        reserve_directory()?;
        let file = hold_regular_skill_directory(&path)?;
        return Ok(OpenedSkillEntry::Directory { path, file });
    }
    if metadata.is_file() {
        if skip_dirty_entrypoint {
            return Ok(OpenedSkillEntry::SkipDirtyEntrypoint);
        }
        reserve_file()?;
        let file = open_regular_skill_file(&path)
            .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
        if !crate::fs_primitives::opened_metadata_is_regular_file(
            &file
                .metadata()
                .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?,
        ) {
            return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
        }
        return Ok(OpenedSkillEntry::File(file));
    }
    Ok(OpenedSkillEntry::Omission(SkillOmissionKind::NonRegular))
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
pub(super) fn open_and_classify_entry(
    directory: &File,
    directory_path: &Path,
    entry: SkillDirectoryEntry,
    skip_dirty_entrypoint: bool,
    reserve_directory: impl FnOnce() -> Result<(), ReviewRequestBuildError>,
    reserve_file: impl FnOnce() -> Result<(), ReviewRequestBuildError>,
) -> Result<OpenedSkillEntry, ReviewRequestBuildError> {
    if skip_dirty_entrypoint && entry.kind == Some(DT_DIRECTORY) {
        return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
    }
    let child = match open_at(directory, &entry.name, O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC) {
        Ok(child) => child,
        Err(_) if name_is_symlink_at(directory, &entry.name) => {
            return Ok(OpenedSkillEntry::Omission(SkillOmissionKind::Symlink));
        }
        Err(error)
            if skip_dirty_entrypoint
                && (error.kind() == std::io::ErrorKind::NotFound
                    || entry.kind == Some(DT_REGULAR)) =>
        {
            return Ok(OpenedSkillEntry::SkipDirtyEntrypoint);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
        }
        Err(_) => return Err(ReviewRequestBuildError::AgentSkillReadFailed),
    };
    let metadata = child
        .metadata()
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    if entry.inode.is_some_and(|inode| {
        use std::os::unix::fs::MetadataExt as _;
        metadata.ino() != inode
    }) {
        return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
    }
    if metadata.file_type().is_symlink() {
        return Ok(OpenedSkillEntry::Omission(SkillOmissionKind::Symlink));
    }
    if metadata.is_dir() {
        if skip_dirty_entrypoint {
            return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
        }
        reserve_directory()?;
        return Ok(OpenedSkillEntry::Directory {
            path: directory_path.join(&entry.name),
            file: child,
        });
    }
    if metadata.is_file() {
        if skip_dirty_entrypoint {
            return Ok(OpenedSkillEntry::SkipDirtyEntrypoint);
        }
        reserve_file()?;
        return Ok(OpenedSkillEntry::File(child));
    }
    Ok(OpenedSkillEntry::Omission(SkillOmissionKind::NonRegular))
}

#[cfg(not(any(windows, all(unix, any(target_os = "linux", target_os = "macos")))))]
pub(super) fn open_and_classify_entry(
    _directory: &File,
    _directory_path: &Path,
    _entry: SkillDirectoryEntry,
    _skip_dirty_entrypoint: bool,
    _reserve_directory: impl FnOnce() -> Result<(), ReviewRequestBuildError>,
    _reserve_file: impl FnOnce() -> Result<(), ReviewRequestBuildError>,
) -> Result<OpenedSkillEntry, ReviewRequestBuildError> {
    Err(ReviewRequestBuildError::AgentSkillReadFailed)
}

#[cfg(windows)]
pub(super) fn visit_skill_directory_entries(
    _directory: &File,
    path: &Path,
    visit: &mut impl FnMut(SkillDirectoryEntry) -> Result<(), ReviewRequestBuildError>,
) -> Result<(), ReviewRequestBuildError> {
    for entry in
        std_fs::read_dir(path).map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?
    {
        let entry = entry.map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
        visit(SkillDirectoryEntry {
            name: entry.file_name(),
        })?;
    }
    Ok(())
}

// This dirent layout is verified only for 64-bit Linux/macOS. In particular,
// 32-bit Linux uses a different inode layout and must fail closed below.
#[cfg(all(
    unix,
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "macos")
))]
pub(super) fn visit_skill_directory_entries(
    directory: &File,
    _path: &Path,
    visit: &mut impl FnMut(SkillDirectoryEntry) -> Result<(), ReviewRequestBuildError>,
) -> Result<(), ReviewRequestBuildError> {
    read_skill_directory_descriptor(directory, visit)
}

#[cfg(all(unix, target_pointer_width = "64", target_os = "linux"))]
#[repr(C)]
struct SkillDirectoryRecord {
    inode: u64,
    _offset: i64,
    _record_length: u16,
    file_type: u8,
    name: [std::ffi::c_char; 0],
}

#[cfg(all(unix, target_pointer_width = "64", target_os = "macos"))]
#[repr(C)]
struct SkillDirectoryRecord {
    inode: u64,
    _seek_offset: u64,
    _record_length: u16,
    _name_length: u16,
    file_type: u8,
    name: [std::ffi::c_char; 0],
}

#[cfg(all(
    unix,
    target_pointer_width = "64",
    any(target_os = "linux", target_os = "macos")
))]
fn read_skill_directory_descriptor(
    directory: &File,
    visit: &mut impl FnMut(SkillDirectoryEntry) -> Result<(), ReviewRequestBuildError>,
) -> Result<(), ReviewRequestBuildError> {
    use std::ffi::{CStr, c_char, c_int};
    use std::os::fd::IntoRawFd as _;
    use std::os::unix::ffi::OsStringExt as _;

    #[repr(C)]
    struct DirectoryStream {
        _opaque: [u8; 0],
    }

    unsafe extern "C" {
        #[cfg_attr(
            all(target_os = "macos", target_arch = "x86_64"),
            link_name = "fdopendir$INODE64"
        )]
        fn fdopendir(descriptor: c_int) -> *mut DirectoryStream;
        #[cfg_attr(
            all(target_os = "macos", target_arch = "x86_64"),
            link_name = "readdir$INODE64"
        )]
        fn readdir(directory: *mut DirectoryStream) -> *mut SkillDirectoryRecord;
        fn closedir(directory: *mut DirectoryStream) -> c_int;
        fn close(descriptor: c_int) -> c_int;
        #[cfg(target_os = "linux")]
        fn __errno_location() -> *mut c_int;
        #[cfg(target_os = "macos")]
        fn __error() -> *mut c_int;
    }

    struct Stream(*mut DirectoryStream);
    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: the stream owns the descriptor transferred to fdopendir.
            unsafe {
                closedir(self.0);
            }
        }
    }

    let descriptor = directory
        .try_clone()
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?
        .into_raw_fd();
    // SAFETY: `descriptor` is an owned duplicate of an open directory fd.
    let stream = unsafe { fdopendir(descriptor) };
    if stream.is_null() {
        // SAFETY: fdopendir did not take ownership when it failed.
        unsafe {
            close(descriptor);
        }
        return Err(ReviewRequestBuildError::AgentSkillReadFailed);
    }
    let stream = Stream(stream);
    loop {
        // POSIX readdir signals end-of-directory and errors with the same null
        // pointer, so clear and inspect errno for each call.
        #[cfg(target_os = "linux")]
        let errno = unsafe { __errno_location() };
        #[cfg(target_os = "macos")]
        let errno = unsafe { __error() };
        unsafe { *errno = 0 };
        // SAFETY: `stream` remains live until the loop exits.
        let record = unsafe { readdir(stream.0) };
        if record.is_null() {
            if unsafe { *errno } != 0 {
                return Err(ReviewRequestBuildError::AgentSkillReadFailed);
            }
            break;
        }
        let name_offset = std::mem::offset_of!(SkillDirectoryRecord, name);
        // SAFETY: `readdir` returned a valid native dirent whose name field is
        // a NUL-terminated byte string for the lifetime of the next call.
        let name =
            unsafe { CStr::from_ptr((record.cast::<u8>().add(name_offset)).cast::<c_char>()) };
        let bytes = name.to_bytes();
        if bytes == b"." || bytes == b".." {
            continue;
        }
        // SAFETY: `record` points to a valid platform dirent with the declared
        // ABI layout for this target.
        let inode = unsafe { (*record).inode };
        let kind = unsafe { (*record).file_type };
        visit(SkillDirectoryEntry {
            name: std::ffi::OsString::from_vec(bytes.to_vec()),
            inode: Some(inode),
            kind: Some(kind),
        })?;
    }
    Ok(())
}

#[cfg(all(
    unix,
    not(all(
        target_pointer_width = "64",
        any(target_os = "linux", target_os = "macos")
    ))
))]
pub(super) fn visit_skill_directory_entries(
    _directory: &File,
    _path: &Path,
    _visit: &mut impl FnMut(SkillDirectoryEntry) -> Result<(), ReviewRequestBuildError>,
) -> Result<(), ReviewRequestBuildError> {
    Err(ReviewRequestBuildError::AgentSkillReadFailed)
}

#[cfg(not(any(windows, unix)))]
pub(super) fn visit_skill_directory_entries(
    _directory: &File,
    _path: &Path,
    _visit: &mut impl FnMut(SkillDirectoryEntry) -> Result<(), ReviewRequestBuildError>,
) -> Result<(), ReviewRequestBuildError> {
    Err(ReviewRequestBuildError::AgentSkillReadFailed)
}

/// On Windows, directory handles deny write/delete sharing. Every directory
/// reached below the authenticated root remains held through file reads.
#[cfg(windows)]
fn hold_regular_skill_directory(path: &Path) -> Result<File, ReviewRequestBuildError> {
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    let file = crate::fs_primitives::open_directory_no_follow(path, FILE_SHARE_READ.0)
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    let metadata = file
        .metadata()
        .map_err(|_| ReviewRequestBuildError::AgentSkillReadFailed)?;
    if !crate::fs_primitives::opened_metadata_is_regular_directory(&metadata) {
        return Err(ReviewRequestBuildError::AgentSkillSourceChanged);
    }
    Ok(file)
}

#[cfg(windows)]
fn open_regular_skill_file(path: &Path) -> std::io::Result<File> {
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    crate::fs_primitives::open_entry_no_follow(path, FILE_SHARE_READ.0)
}

pub(super) fn open_skill_file(
    root: &SkillOriginRoot,
    relative_path: &str,
) -> std::io::Result<File> {
    let components = validated_skill_relative_components(relative_path).map_err(|error| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, error.to_string())
    })?;
    open_skill_file_components(root, &components)
}

#[cfg(windows)]
fn open_skill_file_components(
    root: &SkillOriginRoot,
    components: &[&str],
) -> std::io::Result<File> {
    let (filename, directories) = components
        .split_last()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "empty Skill path"))?;
    let mut path = root.canonical_root().to_path_buf();
    let mut held = Vec::with_capacity(directories.len());
    for component in directories {
        path.push(component);
        held.push(
            hold_regular_skill_directory(&path)
                .map_err(|error| std::io::Error::other(error.to_string()))?,
        );
    }
    path.push(filename);
    open_regular_skill_file(&path)
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
fn open_skill_file_components(
    root: &SkillOriginRoot,
    components: &[&str],
) -> std::io::Result<File> {
    let mut directory = root.directory().try_clone()?;
    for (index, component) in components.iter().enumerate() {
        let next = open_at(
            &directory,
            std::ffi::OsStr::new(component),
            O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC,
        )?;
        let metadata = next.metadata()?;
        if index + 1 == components.len() {
            if !metadata.is_file() || crate::fs_primitives::opened_metadata_is_reparse(&metadata) {
                return Err(std::io::Error::other(
                    "Agent Skill source is not a regular file",
                ));
            }
            return Ok(next);
        }
        if !metadata.is_dir() || crate::fs_primitives::opened_metadata_is_reparse(&metadata) {
            return Err(std::io::Error::other(
                "Agent Skill path component is not a directory",
            ));
        }
        directory = next;
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        "Agent Skill supporting path is empty",
    ))
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn open_skill_file_components(_: &SkillOriginRoot, _: &[&str]) -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no descriptor-relative Agent Skill file open is available on this target",
    ))
}

#[cfg(not(any(windows, unix)))]
fn open_skill_file_components(_: &SkillOriginRoot, _: &[&str]) -> std::io::Result<File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "no no-follow Agent Skill file open is available on this target",
    ))
}
