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

    /// The staged path, for tests that inject a fault once the bytes are on
    /// disk.
    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path {
        self.temp.path()
    }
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
    fn a_staged_file_publishes_the_complete_file_and_leaves_no_stage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.toml");
        std::fs::write(&path, "old").unwrap();

        let mut staged = StagedFile::create_in(dir.path(), PREFIX, ".tmp").unwrap();
        staged.write_all(b"new").unwrap();
        staged.sync_all().unwrap();
        staged.persist(&path).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
    }

    #[test]
    fn a_failed_publish_leaves_the_destination_and_no_stage() {
        // A directory cannot be replaced by a rename on any platform, so the
        // publish step fails after the bytes were staged. The stage must not
        // survive, and neither must the entry the failure was aimed at.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("occupied");
        std::fs::create_dir(&path).unwrap();

        let mut staged = StagedFile::create_in(dir.path(), PREFIX, ".tmp").unwrap();
        staged.write_all(b"new").unwrap();
        let error = staged.persist(&path).unwrap_err();

        assert_ne!(
            error.kind(),
            io::ErrorKind::NotFound,
            "the failure is the publish, not the stage"
        );
        assert!(staging_files(dir.path()).is_empty(), "no stage left behind");
        assert!(path.is_dir(), "the previous entry is untouched");
    }

    #[test]
    fn a_staged_file_dropped_without_persist_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut staged = StagedFile::create_in(dir.path(), PREFIX, ".tmp").unwrap();
            staged.write_all(b"unpublished").unwrap();
            staged.sync_all().unwrap();
            assert_eq!(staging_files(dir.path()).len(), 1);
        }
        assert!(staging_files(dir.path()).is_empty());
    }
}
