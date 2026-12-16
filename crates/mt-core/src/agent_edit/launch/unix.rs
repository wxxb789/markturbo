//! Unix image binding and process containment.
//!
//! A verified path is not a stable image: `fexecve` binds an inode and a
//! concurrent in-place write would still change the bytes. The image is
//! therefore copied into a sealed `memfd` (Linux), hashed while it is copied,
//! and executed through `/proc/self/fd/<n>`: the executing bytes are the
//! verified bytes, and the seals refuse further writes, truncation or growth.
//! Platforms that cannot guarantee that immutability fail closed in
//! [`FrozenImage::open`] instead of falling back to a path spawn.
//!
//! The child leads its own process group and every kill targets `-pgid`, so
//! the child and all descendants that stayed in the group are terminated
//! together. A descendant that independently calls `setsid` leaves that group
//! and is outside POSIX process-group scope.

use std::fs::{File, OpenOptions};
use std::io::Read as _;
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::fs::OpenOptionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use super::{LaunchSpec, command, contained};
use crate::agent_edit::AgentEditError;
use crate::fs_primitives::{O_CLOEXEC, O_NOFOLLOW};

const SIGKILL: i32 = 9;
const F_GETFD: i32 = 1;
const F_SETFD: i32 = 2;
const FD_CLOEXEC: i32 = 1;

#[cfg(target_os = "linux")]
const MFD_CLOEXEC: u32 = 0x0001;
#[cfg(target_os = "linux")]
const MFD_ALLOW_SEALING: u32 = 0x0002;
#[cfg(target_os = "linux")]
const F_ADD_SEALS: i32 = 1033;
#[cfg(target_os = "linux")]
const F_SEAL_SEAL: i32 = 0x0001;
#[cfg(target_os = "linux")]
const F_SEAL_SHRINK: i32 = 0x0002;
#[cfg(target_os = "linux")]
const F_SEAL_GROW: i32 = 0x0004;
#[cfg(target_os = "linux")]
const F_SEAL_WRITE: i32 = 0x0008;

unsafe extern "C" {
    fn setpgid(pid: i32, pgid: i32) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
    fn fcntl(fd: i32, command: i32, ...) -> i32;
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn memfd_create(name: *const std::ffi::c_char, flags: u32) -> i32;
    fn write(fd: i32, buffer: *const std::ffi::c_void, count: usize) -> isize;
}

/// The verified image: a sealed descriptor holding exactly the hashed bytes.
pub(crate) struct FrozenImage {
    fd: OwnedFd,
    canonical: PathBuf,
    digest: [u8; 32],
    exec_path: PathBuf,
}

impl FrozenImage {
    pub(crate) fn open(path: &Path) -> Result<Self, AgentEditError> {
        #[cfg(target_os = "linux")]
        {
            Self::open_sealed(path)
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = path;
            Err(AgentEditError::ImageIdentityUnavailable)
        }
    }

    #[cfg(target_os = "linux")]
    fn open_sealed(path: &Path) -> Result<Self, AgentEditError> {
        let mut source = OpenOptions::new()
            .read(true)
            .custom_flags(O_NOFOLLOW | O_CLOEXEC)
            .open(path)
            .map_err(|_| AgentEditError::ImageAccessDenied)?;
        let metadata = source
            .metadata()
            .map_err(|_| AgentEditError::ImageAccessDenied)?;
        if !metadata.is_file() || metadata.file_type().is_symlink() {
            return Err(AgentEditError::ImagePathInvalid);
        }
        let canonical =
            std::fs::canonicalize(path).map_err(|_| AgentEditError::ImageAccessDenied)?;
        let fd = sealed_copy(&mut source, path)?;
        let digest = file_digest(&fd)?;
        let exec_path = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
        if !Path::new("/proc/self/fd").is_dir() {
            return Err(AgentEditError::ImageIdentityUnavailable);
        }
        Ok(Self {
            fd,
            canonical,
            digest,
            exec_path,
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

/// The process group one run's tree lives in.
#[derive(Clone, Copy)]
pub(crate) struct Containment {
    pgid: i32,
}

impl Containment {
    pub(crate) fn kill(&self) {
        // SAFETY: `kill` with a negative pid signals that process group; a
        // vanished group returns ESRCH and is ignored.
        unsafe {
            kill(-self.pgid, SIGKILL);
        }
    }
}

/// Spawn the sealed image in its own process group. The descriptor is
/// inherited across the exec and then closed in the parent.
pub(crate) fn spawn(
    image: &FrozenImage,
    spec: &LaunchSpec<'_>,
) -> Result<super::ContainedChild, AgentEditError> {
    let fd = image.fd.as_raw_fd();
    set_cloexec(fd, false).map_err(|_| AgentEditError::SpawnFailed)?;
    let mut command = command(&image.exec_path, spec);
    // SAFETY: `pre_exec` runs after fork before exec; `setpgid` is
    // async-signal-safe and only touches the child's own process group.
    unsafe {
        command.pre_exec(|| {
            if setpgid(0, 0) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    let spawned = command.spawn();
    let child = spawned.map_err(|_| AgentEditError::SpawnFailed)?;
    let pgid: i32 = child
        .id()
        .try_into()
        .map_err(|_| AgentEditError::ContainmentFailed)?;
    if set_cloexec(fd, true).is_err() {
        // SAFETY: the child leads the group and has not been handed on yet.
        unsafe {
            kill(-pgid, SIGKILL);
        }
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
        return Err(AgentEditError::ContainmentFailed);
    }
    Ok(contained(child, Containment { pgid }))
}

fn set_cloexec(fd: RawFd, enabled: bool) -> std::io::Result<()> {
    // SAFETY: `fcntl` with F_GETFD reads the descriptor flags of a live fd.
    let flags = unsafe { fcntl(fd, F_GETFD) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let flags = if enabled {
        flags | FD_CLOEXEC
    } else {
        flags & !FD_CLOEXEC
    };
    // SAFETY: F_SETFD takes an int argument and the fd is live.
    if unsafe { fcntl(fd, F_SETFD, flags) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn sealed_copy(source: &mut File, path: &Path) -> Result<OwnedFd, AgentEditError> {
    // The image's own name travels with the memfd, so the executed program can
    // still tell which release image it is once `/proc/self/exe` names the
    // anonymous inode rather than a file path.
    let stem: String = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_else(|| "agent".to_owned())
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '-' || character == '.' {
                character
            } else {
                '-'
            }
        })
        .collect();
    let name = std::ffi::CString::new(format!("mt-stub-{stem}"))
        .map_err(|_| AgentEditError::ImageIdentityUnavailable)?;
    // SAFETY: the name is a NUL-terminated C string and the flags are the
    // documented memfd flags.
    let descriptor = unsafe { memfd_create(name.as_ptr(), MFD_CLOEXEC | MFD_ALLOW_SEALING) };
    if descriptor < 0 {
        return Err(AgentEditError::ImageIdentityUnavailable);
    }
    // SAFETY: memfd_create returned a new owned descriptor.
    let fd = unsafe { OwnedFd::from_raw_fd(descriptor) };
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = source
            .read(&mut buffer)
            .map_err(|_| AgentEditError::ImageAccessDenied)?;
        if read == 0 {
            break;
        }
        let mut written = 0;
        while written < read {
            // SAFETY: the destination fd is a live memfd and the pointer
            // covers the remaining bytes of `buffer`.
            let count = unsafe {
                write(
                    fd.as_raw_fd(),
                    buffer[written..].as_ptr().cast::<std::ffi::c_void>(),
                    read - written,
                )
            };
            if count <= 0 {
                return Err(AgentEditError::ImageIdentityUnavailable);
            }
            written += count as usize;
        }
    }
    let seals = F_SEAL_WRITE | F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_SEAL;
    // SAFETY: F_ADD_SEALS takes an int seal mask and the fd is live.
    if unsafe { fcntl(fd.as_raw_fd(), F_ADD_SEALS, seals) } < 0 {
        return Err(AgentEditError::ImageIdentityUnavailable);
    }
    Ok(fd)
}

/// The digest of the sealed image's bytes, read back from the descriptor the
/// child will execute.
#[cfg(target_os = "linux")]
fn file_digest(fd: &OwnedFd) -> Result<[u8; 32], AgentEditError> {
    use std::os::unix::fs::FileExt as _;

    let file = File::from(
        fd.try_clone()
            .map_err(|_| AgentEditError::ImageIdentityUnavailable)?,
    );
    let mut hasher = Sha256::new();
    let mut offset = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file
            .read_at(&mut buffer, offset)
            .map_err(|_| AgentEditError::ImageIdentityUnavailable)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        offset += read as u64;
    }
    Ok(hasher.finalize().into())
}

#[cfg(any(test, feature = "test-support"))]
impl FrozenImage {
    /// A duplicate of the sealed descriptor, so a test can prove the seals
    /// refuse mutation.
    pub(crate) fn test_clone_fd(&self) -> std::io::Result<OwnedFd> {
        self.fd.try_clone()
    }
}
