//! The isolated per-invocation scratch tree.
//!
//! One fresh directory under the OS temp root owns the empty `work/` the
//! adapter runs in, the empty `agent-dir/` passed as both `--agent-dir` and
//! `PI_CODING_AGENT_DIR`, and empty home and temp directories that keep user
//! configuration unreachable. The root is deleted when the run's preparation
//! is dropped, and the generated `models.json` carries an environment
//! reference rather than a secret.

use std::fs::{self, File};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::AgentEditError;

/// The scratch root one prepared run owns.
#[derive(Debug)]
pub(super) struct ScratchDirs {
    work: PathBuf,
    agent_dir: PathBuf,
    home: PathBuf,
    temp: PathBuf,
    _owned: TempDir,
}

impl ScratchDirs {
    /// Create the tree and write the restricted model configuration.
    pub(super) fn create(models_json: &str) -> Result<Self, AgentEditError> {
        let owned = tempfile::Builder::new()
            .prefix("markturbo-agent-edit-")
            .tempdir()
            .map_err(|_| AgentEditError::ScratchUnavailable)?;
        let root = crate::workspace::long_path(owned.path());
        let work = root.join("work");
        let agent_dir = root.join("agent-dir");
        let home = root.join("home");
        let temp = root.join("tmp");
        for directory in [&work, &agent_dir, &home, &temp] {
            fs::create_dir(directory).map_err(|_| AgentEditError::ScratchUnavailable)?;
        }
        let mut file = open_private(&agent_dir.join("models.json"))?;
        file.write_all(models_json.as_bytes())
            .and_then(|()| file.flush())
            .map_err(|_| AgentEditError::ScratchUnavailable)?;
        drop(file);
        Ok(Self {
            work,
            agent_dir,
            home,
            temp,
            _owned: owned,
        })
    }

    pub(super) fn work(&self) -> &Path {
        &self.work
    }

    pub(super) fn agent_dir(&self) -> &Path {
        &self.agent_dir
    }

    pub(super) fn home(&self) -> &Path {
        &self.home
    }

    pub(super) fn temp(&self) -> &Path {
        &self.temp
    }
}

fn open_private(path: &Path) -> Result<File, AgentEditError> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
        .open(path)
        .map_err(|_| AgentEditError::ScratchUnavailable)
}
