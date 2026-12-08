//! The companion CJK face: Source Han Sans CN VF 2.005 (Adobe, SIL Open Font
//! License 1.1), one variable OpenType file whose named instances cover the
//! weights the UI sets (300, 400, 500).
//!
//! It is not shipped in the executable. It is fetched only when the person
//! asks for it, from the one pinned URL, and kept privately in MarkTurbo's
//! data directory (`<data>/fonts/`); nothing is installed system-wide. The
//! request carries no document content, and no part of this module runs it
//! by itself: no background, startup or retried request.
//!
//! A file is trusted only after its size and SHA-256 match the pinned ones.
//! A download streams into a temporary file in the data directory, hard
//! capped at the pinned size, and is renamed into `fonts/` only once verified.
//! A stored file that no longer verifies is never loaded; failure to remove
//! it is reported.

use std::fs::{self, OpenOptions};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};

#[cfg(feature = "model-transport")]
mod transport;

#[cfg(test)]
mod tests;

/// The pinned download: the 2.005R release's Simplified Chinese subset.
pub const URL: &str = "https://raw.githubusercontent.com/adobe-fonts/source-han-sans/2.005R/Variable/OTF/Subset/SourceHanSansCN-VF.otf";
/// The host [`URL`] names, as the disclosure states it.
pub const HOST: &str = "raw.githubusercontent.com";
/// The pinned file's size in bytes.
pub const SIZE: u64 = 15_636_088;
/// The pinned file's SHA-256, lowercase hex.
pub const SHA256: &str = "ad10f878ea1af97d66ec8bd10eb39798784f3a1ee3d5987a570ef6083f941ef3";
/// The licence the face is distributed under.
pub const LICENSE: &str = "SIL Open Font License 1.1";
/// The file's name in the fonts directory.
pub const FILE_NAME: &str = "SourceHanSansCN-VF.otf";
const PARTIAL_PREFIX: &str = ".companion-font-";
const PARTIAL_SUFFIX: &str = ".part";

/// The companion font in one data directory: where it lives, and the source
/// and digest it must match.
///
/// Every disk operation on the companion file holds the lifecycle lock;
/// only the network fetch runs outside it.
///
/// Built from the pinned constants ([`CompanionFont::in_data_dir`]); only a
/// test build can name another source ([`CompanionFont::with_source`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanionFont {
    dir: PathBuf,
    url: String,
    size: u64,
    sha256: String,
}

/// Why a download did not install the font. Content-free: it names the
/// stage, never a path, a URL or a byte of the response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadError {
    /// No answer, a failed or non-success response, or a stalled stream.
    Network,
    /// The response was not the pinned file: wrong size or wrong digest.
    Verification,
    /// The file could not be saved or read back.
    Disk,
    /// The newly installed file could not be removed after a failed read-back.
    Removal,
    /// The person cancelled it.
    Cancelled,
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Network => "the font download did not complete",
            Self::Verification => "the downloaded file is not the pinned font",
            Self::Disk => "the font could not be saved or read back",
            Self::Removal => "the font could not be removed",
            Self::Cancelled => "the font download was cancelled",
        })
    }
}

impl std::error::Error for DownloadError {}

/// Cancellation for one companion-font download.
///
/// Cancellation succeeds only before the verified file begins committing.
#[derive(Debug, Default)]
pub struct DownloadControl(AtomicU8);

impl DownloadControl {
    const ACTIVE: u8 = 0;
    const CANCELLED: u8 = 1;
    const COMMITTING: u8 = 2;

    /// Marks the download cancelled if file commit has not started.
    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(
                Self::ACTIVE,
                Self::CANCELLED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    /// Whether the final file-install phase has begun.
    pub fn is_committing(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::COMMITTING
    }

    #[cfg(feature = "model-transport")]
    fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire) == Self::CANCELLED
    }

    #[cfg(feature = "model-transport")]
    fn begin_commit(&self) -> Result<(), DownloadError> {
        match self.0.compare_exchange(
            Self::ACTIVE,
            Self::COMMITTING,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => Ok(()),
            Err(_) => Err(DownloadError::Cancelled),
        }
    }
}

impl CompanionFont {
    /// The pinned font below `data_dir` (`<data_dir>/fonts/`).
    pub fn in_data_dir(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("fonts"),
            url: URL.to_owned(),
            size: SIZE,
            sha256: SHA256.to_owned(),
        }
    }

    /// The pinned font in this user's data directory
    /// ([`crate::runtime_paths::data_dir`]); `None` without one.
    pub fn locate() -> Option<Self> {
        Some(Self::in_data_dir(&crate::runtime_paths::data_dir()?))
    }

    /// A test's own source: `url` serves the file, and `expected` is the
    /// exact file that must arrive. Not compiled into a release build.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_source(data_dir: &Path, url: &str, expected: &[u8]) -> Self {
        Self {
            dir: data_dir.join("fonts"),
            url: url.to_owned(),
            size: expected.len() as u64,
            sha256: crate::hex::sha256(expected),
        }
    }

    /// The size the file must have, in bytes (the progress total).
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Where the verified file lives.
    pub fn path(&self) -> PathBuf {
        self.dir.join(FILE_NAME)
    }

    /// Removes abandoned partial downloads left behind by a crashed process.
    pub fn cleanup_stale_parts(&self) -> io::Result<()> {
        let data_dir = self.data_dir();
        match fs::metadata(data_dir) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
            Ok(_) => {}
        }
        let _lifecycle = self.lock_lifecycle()?;
        let entries = match fs::read_dir(data_dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with(PARTIAL_PREFIX)
                || !name.ends_with(PARTIAL_SUFFIX)
                || !entry.file_type()?.is_file()
            {
                continue;
            }
            let path = entry.path();
            let file = match OpenOptions::new().read(true).write(true).open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            match file.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(std::fs::TryLockError::Error(error)) => return Err(error),
            }
            // A live download locks its part before releasing the lifecycle lock.
            drop(file);
            match fs::remove_file(path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// The verified font, for registration: `None` when it is absent, or when
    /// a file that does not match the pinned size and digest has been removed.
    /// Returns an error if the stored file cannot be read or discarded.
    pub fn load(&self) -> io::Result<Option<Vec<u8>>> {
        let _lock = match self.lock_lifecycle() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        match self.read_verified(&self.path()) {
            Ok(Some(bytes)) => Ok(Some(bytes)),
            Ok(None) => {
                log::warn!("companion font: the stored file does not verify; removing it");
                self.remove_unlocked()?;
                Ok(None)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read_verified(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        let len = fs::metadata(path)?.len();
        if len != self.size {
            return Ok(None);
        }
        let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        // The file can change after the metadata check; read at most one extra byte.
        fs::File::open(path)?
            .take(self.size + 1)
            .read_to_end(&mut bytes)?;
        Ok(self.verifies(&bytes).then_some(bytes))
    }

    /// Deletes the file; an absent file is already removed.
    pub fn remove(&self) -> io::Result<()> {
        let _lock = match self.lock_lifecycle() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            result => result?,
        };
        self.remove_unlocked()
    }

    fn remove_unlocked(&self) -> io::Result<()> {
        match fs::remove_file(self.path()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn data_dir(&self) -> &Path {
        self.dir
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
    }

    /// Locks the companion-file lifecycle across cooperating processes. The
    /// sentinel stays beside `fonts/`; a missing data directory means there is
    /// no companion file to inspect or remove.
    fn lock_lifecycle(&self) -> io::Result<fs::File> {
        let lock_path = self.data_dir().join(".companion-font.lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(lock_path)?;
        lock.lock()?;
        Ok(lock)
    }

    fn verifies(&self, bytes: &[u8]) -> bool {
        bytes.len() as u64 == self.size && crate::hex::sha256(bytes) == self.sha256
    }
}
