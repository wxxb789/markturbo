//! Where the translation cache may live, and where it may never.
//!
//! The database is per-user application state, so its directory and every file
//! SQLite writes beside it are verified before any open, write or delete. A
//! path that resolves inside a Git worktree, redirects outside the verified
//! directory, is a file-level symlink or junction, or has a second hard link is
//! refused fail-open: the caller degrades to a cache miss and never touches the
//! redirected target.

use std::io;
use std::path::{Path, PathBuf};

/// The database's file name inside the per-user data directory.
pub const CACHE_FILE_NAME: &str = "translation-cache.db";

/// The two files SQLite keeps beside a WAL database.
const SIDECARS: [&str; 2] = ["-wal", "-shm"];

/// Why the cache declined to use a path. Content-free: it is safe to log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No per-user data directory is available.
    NoDataDirectory,
    /// The resolved path is inside a Git worktree (including a `.git` file).
    GitWorktree,
    /// A path component or DB file redirects outside the verified directory.
    Redirected,
    /// The database or a sidecar is a symbolic link or junction.
    Symlink,
    /// The database or a sidecar has a second hard link.
    HardLink,
    /// An inspected path is not the kind of file the cache owns.
    UnexpectedFile,
    /// The filesystem could not be inspected.
    Unavailable,
}

impl Refusal {
    /// A short diagnostic fragment without any path or file name.
    pub const fn label(self) -> &'static str {
        match self {
            Refusal::NoDataDirectory => "no data directory",
            Refusal::GitWorktree => "inside a git worktree",
            Refusal::Redirected => "redirected outside the data directory",
            Refusal::Symlink => "symbolic link",
            Refusal::HardLink => "hard link",
            Refusal::UnexpectedFile => "unexpected file type",
            Refusal::Unavailable => "filesystem inspection failed",
        }
    }
}

/// The production cache path below `runtime_paths::data_dir()`.
pub(crate) fn default_cache_path() -> Result<PathBuf, Refusal> {
    let dir = crate::runtime_paths::data_dir().ok_or(Refusal::NoDataDirectory)?;
    cache_path_in(&dir)
}

/// The cache path inside one explicit data directory, verified for use.
pub(crate) fn cache_path_in(dir: &Path) -> Result<PathBuf, Refusal> {
    let resolved = resolve_directory(dir)?;
    refuse_git_worktree(&resolved)?;
    let path = resolved.join(CACHE_FILE_NAME);
    verify_database_files(&path)?;
    Ok(path)
}

/// Create the data directory (only when a write is about to happen), then
/// verify the freshly resolved directory once more.
pub(crate) fn prepare_directory(path: &Path) -> Result<(), Refusal> {
    let Some(parent) = path.parent() else {
        return Err(Refusal::Unavailable);
    };
    if !parent.exists() {
        std::fs::create_dir_all(parent).map_err(|_| Refusal::Unavailable)?;
    }
    let resolved = resolve_directory(parent)?;
    refuse_git_worktree(&resolved)?;
    if resolved != parent {
        return Err(Refusal::Redirected);
    }
    verify_database_files(path)
}

/// Resolve a directory even when its leaf does not exist yet: canonicalize the
/// nearest existing ancestor, then append the missing components.
fn resolve_directory(dir: &Path) -> Result<PathBuf, Refusal> {
    let absolute = std::path::absolute(dir).map_err(|_| Refusal::Unavailable)?;
    let resolved = resolve_with_missing(&absolute)?;
    match std::fs::symlink_metadata(&resolved) {
        Ok(metadata) if metadata.is_dir() => Ok(resolved),
        Ok(_) => Err(Refusal::UnexpectedFile),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(resolved),
        Err(_) => Err(Refusal::Unavailable),
    }
}

fn resolve_with_missing(path: &Path) -> Result<PathBuf, Refusal> {
    let mut missing = Vec::new();
    let mut cursor = path;
    loop {
        match std::fs::symlink_metadata(cursor) {
            Ok(_) => {
                let mut resolved =
                    std::fs::canonicalize(cursor).map_err(|_| Refusal::Redirected)?;
                for component in missing.iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let Some(name) = cursor.file_name() else {
                    return Err(Refusal::Unavailable);
                };
                missing.push(name.to_owned());
                cursor = cursor.parent().ok_or(Refusal::Unavailable)?;
            }
            Err(_) => return Err(Refusal::Unavailable),
        }
    }
}

fn refuse_git_worktree(path: &Path) -> Result<(), Refusal> {
    if path
        .ancestors()
        .any(|ancestor| ancestor.join(".git").symlink_metadata().is_ok())
    {
        return Err(Refusal::GitWorktree);
    }
    Ok(())
}

/// Refuse a database or sidecar that is a link, a junction, or shared by more
/// than one directory entry.
pub(crate) fn verify_database_files(path: &Path) -> Result<(), Refusal> {
    for candidate in database_files(path) {
        let metadata = match std::fs::symlink_metadata(&candidate) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return Err(Refusal::Unavailable),
        };
        if metadata.file_type().is_symlink() {
            return Err(Refusal::Symlink);
        }
        if !metadata.is_file() {
            return Err(Refusal::UnexpectedFile);
        }
        if link_count(&candidate)? > 1 {
            return Err(Refusal::HardLink);
        }
        let resolved = std::fs::canonicalize(&candidate).map_err(|_| Refusal::Redirected)?;
        let parent = resolve_directory(path.parent().ok_or(Refusal::Unavailable)?)?;
        if resolved.parent() != Some(parent.as_path()) {
            return Err(Refusal::Redirected);
        }
    }
    Ok(())
}

/// Delete the database and both sidecars, refusing the whole operation when any
/// of them is redirected or hard-linked.
pub(crate) fn remove_database_files(path: &Path) -> Result<(), Refusal> {
    verify_database_files(path)?;
    for candidate in database_files(path) {
        match std::fs::remove_file(&candidate) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(Refusal::Unavailable),
        }
    }
    Ok(())
}

fn database_files(path: &Path) -> Vec<PathBuf> {
    let mut files = Vec::with_capacity(3);
    files.push(path.to_owned());
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    for suffix in SIDECARS {
        files.push(path.with_file_name(format!("{name}{suffix}")));
    }
    files
}

#[cfg(windows)]
fn link_count(path: &Path) -> Result<u32, Refusal> {
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
    };

    let file = std::fs::File::open(path).map_err(|_| Refusal::Unavailable)?;
    let mut information = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a valid handle and `information` is a valid buffer.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut information) }
        .map_err(|_| Refusal::Unavailable)?;
    Ok(information.nNumberOfLinks)
}

#[cfg(unix)]
fn link_count(path: &Path) -> Result<u32, Refusal> {
    use std::os::unix::fs::MetadataExt as _;

    let metadata = std::fs::metadata(path).map_err(|_| Refusal::Unavailable)?;
    Ok(u32::try_from(metadata.nlink()).unwrap_or(u32::MAX))
}

#[cfg(not(any(windows, unix)))]
fn link_count(_path: &Path) -> Result<u32, Refusal> {
    Ok(1)
}
