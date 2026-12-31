//! Staged, synced, then persisted replacement of small state files.
//!
//! Writing a state file in place can be observed torn. One sibling temporary,
//! an fsync, and an atomic publish make the replacement all-or-nothing, and
//! dropping the stage removes it when any step fails.
//!
//! Callers keep their own staging prefixes and error surfaces. The document
//! commit protocol in [`crate::document::io::commit`] stays separate: it
//! races external writers and works through recovery links, which this module
//! deliberately does not.

use std::fs::File;
use std::io::{self, Write as _};
use std::path::Path;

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
        self.temp
            .persist(path)
            .map(|_persisted| ())
            .map_err(|error| error.error)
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
