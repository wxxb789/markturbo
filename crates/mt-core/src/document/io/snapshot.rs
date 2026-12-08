//! Consistent file-snapshot reading, object identity, and source-path checks.

use std::{
    fs::File,
    io::{Read, Seek},
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
use crate::fs_primitives::{O_CLOEXEC, O_NONBLOCK};

/// Stable identity for one filesystem object.
///
/// Windows supplies this from an open file handle, so replacing a path with a
/// distinct file remains detectable even when the replacement preserves bytes,
/// length, and modification time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileObjectId {
    pub volume_serial_number: u64,
    pub file_id: [u8; 16],
}

/// What we knew about a file when we last read or wrote it.
///
/// The cheap metadata remains useful for rejecting obvious changes, but the
/// digest is authoritative when both length and observable mtime are unchanged.
/// Filesystems with coarse timestamps make that case ordinary, not theoretical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
    pub digest: [u8; 32],
    pub object_id: Option<FileObjectId>,
}

impl FileStamp {
    pub fn of(path: &Path) -> std::io::Result<Self> {
        Ok(read_snapshot(path)?.stamp)
    }

    pub(crate) fn from_bytes(
        meta: &std::fs::Metadata,
        bytes: &[u8],
        object_id: Option<FileObjectId>,
    ) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
            digest: Sha256::digest(bytes).into(),
            object_id,
        }
    }

    /// True when the file on disk still matches this stamp.
    pub fn matches(&self, path: &Path) -> bool {
        Self::of(path).is_ok_and(|current| current == *self)
    }
}

/// Compare the one spelling first so delete/rename notifications remain
/// useful; fall back to canonical paths while both ends still exist so
/// equivalent link spellings identify the same on-disk source.
pub fn paths_match(left: &Path, right: &Path) -> bool {
    crate::workspace::paths_match(left, right) || {
        #[cfg(any(test, feature = "test-support"))]
        crate::test_probe::note_path_resolution();
        std::fs::canonicalize(left)
            .ok()
            .zip(std::fs::canonicalize(right).ok())
            .is_some_and(|(left, right)| left == right)
    }
}

pub(super) struct FileSnapshot {
    pub(super) bytes: Vec<u8>,
    pub(super) stamp: FileStamp,
}

/// Read one internally consistent view of a path.
///
/// The bytes, metadata, digest, and object identity all come from one open
/// handle: a second handle proves the path still resolves to the same object —
/// same identity, length and modification time — and a second read through the
/// first handle proves the bytes did not change under it, before the snapshot
/// is accepted. The read handle shares writes and deletes (see
/// [`open_snapshot_file`]), so that proof is what turns a concurrent external
/// replace into a retry instead of a torn or stale snapshot; it also lets
/// another editor's atomic save replace the path while this read is live
/// instead of failing on a sharing violation.
pub(super) fn read_snapshot(path: &Path) -> std::io::Result<FileSnapshot> {
    const MAX_ATTEMPTS: usize = 3;

    let mut last_race = None;
    for _ in 0..MAX_ATTEMPTS {
        match read_snapshot_once(path) {
            Ok(Some(snapshot)) => return Ok(snapshot),
            Ok(None) => {
                last_race = Some(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "file changed while being read",
                ));
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::WouldBlock
                ) =>
            {
                last_race = Some(error);
            }
            Err(error) => return Err(error),
        }
    }

    Err(last_race.unwrap_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "file changed while being read",
        )
    }))
}

fn read_snapshot_once(path: &Path) -> std::io::Result<Option<FileSnapshot>> {
    let mut file = open_snapshot_file(path)?;
    let metadata = file.metadata()?;
    let object_id = file_object_id(&file)?;
    let mut bytes = Vec::with_capacity(usize::try_from(metadata.len()).unwrap_or(0));
    file.read_to_end(&mut bytes)?;
    #[cfg(test)]
    crate::test_faults::fire(&crate::test_faults::READ_RACE, ());
    let stamp = FileStamp::from_bytes(&metadata, &bytes, object_id);

    // An in-place overwrite keeps the object, the length and the modification
    // time, so the digest of a second read through the same handle is what
    // tells a torn snapshot from a whole one.
    file.seek(std::io::SeekFrom::Start(0))?;
    let mut again = Vec::with_capacity(bytes.len());
    file.read_to_end(&mut again)?;
    if Sha256::digest(&again).as_slice() != stamp.digest.as_slice() {
        return Ok(None);
    }
    #[cfg(test)]
    crate::test_faults::fire(&crate::test_faults::READ_REREAD, ());

    // The read handle is still open, which is exactly the state another
    // editor's rename-over must survive. The path check comes after the last
    // content read: a replacement during the second read would otherwise pass
    // it because this handle kept returning the old bytes.
    let current = open_snapshot_file(path)?;
    let current_metadata = current.metadata()?;
    if file_object_id(&current)? != object_id
        || current_metadata.len() != metadata.len()
        || current_metadata.modified().ok() != metadata.modified().ok()
    {
        return Ok(None);
    }
    drop(file);

    Ok(Some(FileSnapshot { bytes, stamp }))
}

fn not_regular_file_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file")
}

#[cfg(windows)]
fn open_snapshot_file(path: &Path) -> std::io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle as _;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileType,
        },
    };

    // Share everything: another editor's atomic save (write a temp file, then
    // rename it over this path) needs write and delete access to the path, and
    // denying them made that save fail while this read held the handle.
    // Consistency does not come from the sharing mode but from
    // [`read_snapshot_once`] re-checking the identity, length and modification
    // time and re-reading the bytes before accepting a snapshot, and from
    // [`super::load`] re-checking the source identity around it.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .open(path)?;
    // Bind the regular-file check to the opened handle: a path replaced by a
    // pipe or device after an earlier check must never be read.
    // SAFETY: `file` owns a valid handle.
    if unsafe { GetFileType(HANDLE(file.as_raw_handle())) } != FILE_TYPE_DISK {
        return Err(not_regular_file_error());
    }
    Ok(file)
}

#[cfg(all(unix, any(target_os = "linux", target_os = "macos")))]
fn open_snapshot_file(path: &Path) -> std::io::Result<File> {
    use std::{
        ffi::{CString, c_char, c_int},
        os::fd::{AsRawFd as _, FromRawFd as _},
        os::unix::ffi::OsStrExt as _,
    };

    unsafe extern "C" {
        fn open(path: *const c_char, flags: c_int, ...) -> c_int;
        fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    }

    const UNIX_O_RDONLY: c_int = 0;
    const UNIX_F_GETFL: c_int = 3;
    const UNIX_F_SETFL: c_int = 4;

    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, "NUL in document path")
    })?;
    // `O_NONBLOCK` makes opening a FIFO substituted for the file return at
    // once instead of waiting for a writer. Its handle's own metadata refuses
    // anything that is not a regular file, and the flag is cleared before the
    // read.
    #[cfg(test)]
    crate::test_faults::fire(&crate::test_faults::SNAPSHOT_BEFORE_OPEN, ());
    // SAFETY: `path` is a NUL-terminated path string.
    let descriptor = unsafe { open(path.as_ptr(), UNIX_O_RDONLY | O_NONBLOCK | O_CLOEXEC) };
    if descriptor < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `open` returned a new owned descriptor.
    let file = unsafe { File::from_raw_fd(descriptor) };
    if !file.metadata()?.is_file() {
        return Err(not_regular_file_error());
    }
    // SAFETY: `file` owns a live descriptor.
    let flags = unsafe { fcntl(file.as_raw_fd(), UNIX_F_GETFL) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `file` owns a live descriptor and `flags` came from `F_GETFL`.
    if unsafe { fcntl(file.as_raw_fd(), UNIX_F_SETFL, flags & !O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(file)
}

#[cfg(not(any(windows, all(unix, any(target_os = "linux", target_os = "macos")))))]
fn open_snapshot_file(path: &Path) -> std::io::Result<File> {
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular_file_error());
    }
    Ok(file)
}

/// Prove `path` names a readable regular file, without waiting on a FIFO or a
/// device substituted for it: the one opened handle decides, as it does for a
/// snapshot read.
pub fn readable_regular_file(path: &Path) -> std::io::Result<()> {
    open_snapshot_file(path).map(|_| ())
}

#[cfg(windows)]
pub fn file_object_id(file: &File) -> std::io::Result<Option<FileObjectId>> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx,
        },
    };

    let handle = HANDLE(file.as_raw_handle());
    let mut extended = FILE_ID_INFO::default();
    // SAFETY: `file` owns a valid handle, and `extended` is a writable buffer
    // of exactly the size Windows requires for `FileIdInfo`.
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&raw mut extended).cast(),
            u32::try_from(std::mem::size_of::<FILE_ID_INFO>()).expect("FILE_ID_INFO fits u32"),
        )
    }
    .is_ok()
    {
        return Ok(Some(FileObjectId {
            volume_serial_number: extended.VolumeSerialNumber,
            file_id: extended.FileId.Identifier,
        }));
    }

    let mut legacy = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `file` owns a valid handle and `legacy` is a valid output buffer.
    unsafe { GetFileInformationByHandle(handle, &mut legacy) }.map_err(std::io::Error::other)?;
    let mut file_id = [0; 16];
    file_id[..8].copy_from_slice(
        &(((u64::from(legacy.nFileIndexHigh)) << 32) | u64::from(legacy.nFileIndexLow))
            .to_le_bytes(),
    );
    Ok(Some(FileObjectId {
        volume_serial_number: u64::from(legacy.dwVolumeSerialNumber),
        file_id,
    }))
}

#[cfg(unix)]
pub fn file_object_id(file: &File) -> std::io::Result<Option<FileObjectId>> {
    use std::os::unix::fs::MetadataExt as _;

    let metadata = file.metadata()?;
    let mut file_id = [0u8; 16];
    file_id[..8].copy_from_slice(&metadata.ino().to_le_bytes());
    Ok(Some(FileObjectId {
        volume_serial_number: metadata.dev(),
        file_id,
    }))
}

#[cfg(not(any(windows, unix)))]
pub fn file_object_id(_file: &File) -> std::io::Result<Option<FileObjectId>> {
    Ok(None)
}

/// The filesystem object through which a document was opened.
///
/// A symbolic link is deliberately distinct from a regular file. Replacing a
/// link path atomically would turn it into a regular file, so saves through one
/// target the resolved file only after proving the link still names the same
/// target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceIdentity {
    Regular,
    SymbolicLink {
        link_target: PathBuf,
        resolved_target: PathBuf,
    },
}

#[cfg(windows)]
pub(super) fn open_source_entry_guard(path: &Path) -> std::io::Result<File> {
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    // FILE_FLAG_OPEN_REPARSE_POINT opens the final entry itself. Sharing only
    // reads prevents DeleteFile/rename or a reparse-data write until this guard
    // drops, while allowing ordinary readers.
    crate::fs_primitives::open_entry_no_follow(path, FILE_SHARE_READ.0)
}

pub(super) fn source_identity(path: &Path) -> std::io::Result<SourceIdentity> {
    let metadata = std::fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        let link_target = std::fs::read_link(path)?;
        let unresolved_target = if link_target.is_absolute() {
            link_target.clone()
        } else {
            path.parent().unwrap_or(Path::new(".")).join(&link_target)
        };
        Ok(SourceIdentity::SymbolicLink {
            link_target,
            resolved_target: std::fs::canonicalize(path).unwrap_or(unresolved_target),
        })
    } else {
        Ok(SourceIdentity::Regular)
    }
}

/// Check whether a recovery record still describes the source on disk.
///
/// Windows holds the final path entry open before inspecting any symbolic-link
/// target. This makes a regular-to-link replacement a clean mismatch even when
/// the replacement target cannot be opened, and keeps a matching link stable
/// until the complete loaded identity has been compared.
pub fn recovery_source_matches(
    path: &Path,
    expected_stamp: &FileStamp,
    expected_source_identity: &SourceIdentity,
) -> std::io::Result<bool> {
    #[cfg(windows)]
    let _source_guard = {
        let guard = open_source_entry_guard(path)?;
        let is_name_surrogate = guard.metadata()?.file_type().is_symlink();
        match expected_source_identity {
            SourceIdentity::Regular if is_name_surrogate => return Ok(false),
            SourceIdentity::SymbolicLink { .. } if !is_name_surrogate => return Ok(false),
            SourceIdentity::SymbolicLink { link_target, .. } => {
                if std::fs::read_link(path)? != *link_target {
                    return Ok(false);
                }
            }
            SourceIdentity::Regular => {}
        }
        guard
    };

    #[cfg(not(windows))]
    if source_identity(path)? != *expected_source_identity {
        return Ok(false);
    }

    let loaded = super::load(path)?;
    let matches =
        loaded.stamp == *expected_stamp && loaded.source_identity == *expected_source_identity;
    #[cfg(all(test, windows))]
    crate::test_faults::fire(&crate::test_faults::RECOVERY_SOURCE_MATCH, ());
    Ok(matches)
}
