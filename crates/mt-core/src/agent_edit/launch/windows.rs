//! Windows image binding and process containment.
//!
//! The executed object is proven by a frozen namespace: the verified leaf is
//! held with `FILE_SHARE_READ` only, every ancestor directory from the volume
//! root to the leaf's parent is held with `FILE_LIST_DIRECTORY` and without
//! `FILE_SHARE_DELETE`, and the canonical load path is re-opened after those
//! handles exist and compared against the verified handle's `FILE_ID_INFO`.
//! With that set held, a rename, delete or replacement of the image or any
//! ancestor fails with a sharing violation, so `CreateProcessW` resolves the
//! path to the object whose bytes were verified. The child is created
//! `CREATE_SUSPENDED | CREATE_NO_WINDOW`, attached to a non-breakaway Job
//! Object, and only then resumed.

use std::ffi::c_void;
use std::fs::File;
use std::mem::size_of;
use std::os::windows::fs::FileExt as _;
use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::os::windows::process::{ChildExt as _, CommandExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest as _, Sha256};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FILE_SHARE_READ, FILE_SHARE_WRITE, FileIdInfo,
    GetFileInformationByHandle, GetFileInformationByHandleEx, GetFinalPathNameByHandleW,
    VOLUME_NAME_DOS,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject,
};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED, ResumeThread};

use super::{ContainedChild, LaunchSpec, command, contained};
use crate::{agent_edit::AgentEditError, fs_primitives};

/// The verified image and the namespace handles that keep it that way.
pub(crate) struct FrozenImage {
    /// Held for the run's lifetime: its share mode is what refuses an
    /// in-place write, delete or rename of the verified image.
    _leaf: File,
    /// Held from the volume root down: no component can be swapped.
    _ancestors: Vec<File>,
    canonical: PathBuf,
    digest: [u8; 32],
}

impl FrozenImage {
    /// Open `path` without following a reparse point, hash it from the open
    /// handle, and freeze every ancestor that must stay in place.
    pub(crate) fn open(path: &Path) -> Result<Self, AgentEditError> {
        let leaf =
            fs_primitives::open_entry_no_follow(path, FILE_SHARE_READ.0).map_err(open_error)?;
        let metadata = leaf
            .metadata()
            .map_err(|_| AgentEditError::ImageAccessDenied)?;
        if !fs_primitives::opened_metadata_is_regular_file(&metadata) {
            return Err(AgentEditError::ImagePathInvalid);
        }
        let volume = volume_serial(&leaf)?;
        let canonical = final_path(&leaf)?;
        if !is_drive_path(&canonical) {
            return Err(AgentEditError::ImageIdentityUnavailable);
        }
        let digest = digest_of(&leaf)?;
        let ancestors = freeze_ancestors(&canonical, volume)?;
        // Now that no ancestor can be swapped, prove the canonical path names
        // the object already verified before the run may start.
        let reopened = fs_primitives::open_entry_no_follow(&canonical, FILE_SHARE_READ.0)
            .map_err(open_error)?;
        if file_id(&leaf)? != file_id(&reopened)? {
            return Err(AgentEditError::ImageIdentityUnavailable);
        }
        drop(reopened);
        Ok(Self {
            _leaf: leaf,
            _ancestors: ancestors,
            canonical,
            digest,
        })
    }

    pub(crate) fn canonical(&self) -> &Path {
        &self.canonical
    }

    pub(crate) fn digest(&self) -> [u8; 32] {
        self.digest
    }
}

impl std::fmt::Debug for FrozenImage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FrozenImage")
            .field("canonical", &self.canonical)
            .field("digest", &crate::hex::encode(&self.digest))
            .finish_non_exhaustive()
    }
}

/// The Job Object one run's process tree lives in.
#[derive(Clone)]
pub(crate) struct Containment {
    job: Arc<OwnedHandle>,
}

impl Containment {
    /// Terminate every process in the job. Idempotent, and safe from another
    /// thread while the main thread waits.
    pub(crate) fn kill(&self) {
        let job = HANDLE(self.job.as_raw_handle());
        // SAFETY: the handle is an open Job Object owned by this value.
        unsafe {
            let _ = TerminateJobObject(job, 1);
        }
    }
}

/// Spawn the suspended child, attach it to its job, then resume its one
/// thread. Any failure before the resume terminates the child and fails
/// closed.
pub(crate) fn spawn(
    image: &FrozenImage,
    spec: &LaunchSpec<'_>,
) -> Result<ContainedChild, AgentEditError> {
    let mut command = command(image.canonical(), spec);
    command.creation_flags((CREATE_SUSPENDED | CREATE_NO_WINDOW).0);
    let child = command.spawn().map_err(|_| AgentEditError::SpawnFailed)?;
    start(child, |child| {
        let job = create_job()?;
        // SAFETY: both handles are live: the job is owned by `job`, the
        // process was returned by Command::spawn. The child is suspended.
        unsafe {
            AssignProcessToJobObject(HANDLE(job.as_raw_handle()), HANDLE(child.as_raw_handle()))
        }
        .map_err(|_| AgentEditError::ContainmentFailed)?;
        Ok(job)
    })
}

/// Attach the suspended child, then resume it. The attach step is a
/// parameter so its failure path is exercised with a real suspended process:
/// on failure the child is terminated before it runs one instruction.
fn start(
    mut child: std::process::Child,
    attach: impl FnOnce(&std::process::Child) -> Result<OwnedHandle, AgentEditError>,
) -> Result<ContainedChild, AgentEditError> {
    let job = match attach(&child) {
        Ok(job) => job,
        Err(error) => {
            abort(&mut child);
            return Err(error);
        }
    };
    let thread = child.main_thread_handle();
    // SAFETY: the main thread handle came from the child; the process is
    // suspended, so resuming starts its user code under the job.
    if unsafe { ResumeThread(HANDLE(thread.as_raw_handle())) } == u32::MAX {
        let _ = unsafe { TerminateJobObject(HANDLE(job.as_raw_handle()), 1) };
        let _ = child.wait();
        return Err(AgentEditError::ContainmentFailed);
    }
    Ok(contained(child, Containment { job: Arc::new(job) }))
}

#[cfg(test)]
pub(crate) fn start_for_test(child: std::process::Child) -> Result<ContainedChild, AgentEditError> {
    start(child, |_| Err(AgentEditError::ContainmentFailed))
}

/// Freeze the ancestors of `path` as the load path spells them, so a test can
/// prove a real reparse component is refused at the handle boundary.
#[cfg(test)]
pub(crate) fn freeze_ancestors_for_test(path: &Path) -> Result<(), AgentEditError> {
    let leaf = fs_primitives::open_entry_no_follow(path, FILE_SHARE_READ.0)
        .map_err(|_| AgentEditError::ImagePathInvalid)?;
    let volume = volume_serial(&leaf)?;
    freeze_ancestors(path, volume).map(|_| ())
}

fn create_job() -> Result<OwnedHandle, AgentEditError> {
    // SAFETY: default security attributes and no name.
    let handle =
        unsafe { CreateJobObjectW(None, None) }.map_err(|_| AgentEditError::ContainmentFailed)?;
    // SAFETY: a fresh job handle returned by CreateJobObjectW is owned here.
    let job = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: the handle is live and `info` is a correctly sized, aligned
    // JOBOBJECT_EXTENDED_LIMIT_INFORMATION for the requested class.
    let set = unsafe {
        SetInformationJobObject(
            HANDLE(job.as_raw_handle()),
            JobObjectExtendedLimitInformation,
            (&raw const info).cast::<c_void>(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if set.is_err() {
        return Err(AgentEditError::ContainmentFailed);
    }
    Ok(job)
}

fn abort(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn open_error(error: std::io::Error) -> AgentEditError {
    match error.kind() {
        std::io::ErrorKind::PermissionDenied => AgentEditError::ImageAccessDenied,
        _ => AgentEditError::ImagePathInvalid,
    }
}

fn digest_of(file: &File) -> Result<[u8; 32], AgentEditError> {
    let mut hasher = Sha256::new();
    let mut offset = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file
            .seek_read(&mut buffer, offset)
            .map_err(|_| AgentEditError::ImageAccessDenied)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        offset += read as u64;
    }
    Ok(hasher.finalize().into())
}

fn file_id(file: &File) -> Result<FILE_ID_INFO, AgentEditError> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: the handle is live and the buffer is a correctly sized,
    // aligned FILE_ID_INFO for the FileIdInfo class.
    unsafe {
        GetFileInformationByHandleEx(
            HANDLE(file.as_raw_handle()),
            FileIdInfo,
            (&raw mut info).cast::<c_void>(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(|_| AgentEditError::ImageIdentityUnavailable)?;
    Ok(info)
}

fn volume_serial(file: &File) -> Result<u32, AgentEditError> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is live and `info` is a correctly sized, aligned
    // BY_HANDLE_FILE_INFORMATION.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|_| AgentEditError::ImageIdentityUnavailable)?;
    Ok(info.dwVolumeSerialNumber)
}

fn final_path(file: &File) -> Result<PathBuf, AgentEditError> {
    let mut buffer = vec![0_u16; 512];
    // SAFETY: the handle is live and the buffer is a writable UTF-16 range.
    let length = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            buffer.as_mut_slice(),
            VOLUME_NAME_DOS,
        )
    } as usize;
    if length == 0 {
        return Err(AgentEditError::ImageAccessDenied);
    }
    if length >= buffer.len() {
        buffer.resize(length + 1, 0);
        // SAFETY: the larger buffer is a writable UTF-16 range.
        let retry = unsafe {
            GetFinalPathNameByHandleW(
                HANDLE(file.as_raw_handle()),
                buffer.as_mut_slice(),
                VOLUME_NAME_DOS,
            )
        } as usize;
        if retry == 0 || retry >= buffer.len() {
            return Err(AgentEditError::ImageAccessDenied);
        }
        buffer.truncate(retry);
    } else {
        buffer.truncate(length);
    }
    let text = String::from_utf16_lossy(&buffer);
    if text.starts_with(r"\\?\UNC\") || text.starts_with(r"\\.\") {
        return Err(AgentEditError::ImageIdentityUnavailable);
    }
    let text = match text.strip_prefix(r"\\?\") {
        Some(stripped) => stripped.to_owned(),
        None => text,
    };
    if text.starts_with(r"\\") {
        return Err(AgentEditError::ImageIdentityUnavailable);
    }
    Ok(PathBuf::from(text))
}

fn is_drive_path(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    let bytes = text.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Hold every ancestor from the volume root down: no reparse point, the
/// leaf's volume, and no delete sharing, so nothing on the path can be
/// renamed or replaced while the run holds them.
fn freeze_ancestors(canonical: &Path, volume: u32) -> Result<Vec<File>, AgentEditError> {
    let mut ancestors = Vec::new();
    for ancestor in canonical.ancestors().skip(1) {
        let handle = fs_primitives::open_directory_no_follow(
            ancestor,
            (FILE_SHARE_READ | FILE_SHARE_WRITE).0,
        )
        .map_err(|_| AgentEditError::ImageIdentityUnavailable)?;
        let metadata = handle
            .metadata()
            .map_err(|_| AgentEditError::ImageIdentityUnavailable)?;
        if !fs_primitives::opened_metadata_is_regular_directory(&metadata)
            || volume_serial(&handle)? != volume
        {
            return Err(AgentEditError::ImageIdentityUnavailable);
        }
        ancestors.push(handle);
    }
    // The volume root is an ancestor with no parent of its own; the loop
    // above visits it last. It must not be a mount point either.
    if ancestors.is_empty() {
        return Err(AgentEditError::ImageIdentityUnavailable);
    }
    Ok(ancestors)
}
