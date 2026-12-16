//! Process containment: one child, one killable tree, no post-spawn race.
//!
//! The child is placed in its boundary before any of its user code runs — a
//! non-breakaway Job Object on Windows, its own process group on Unix — and
//! the boundary is torn down on timeout, cancellation, cap overflow or drop.

use std::path::Path;
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};

use super::AgentEditError;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub(crate) use windows::FrozenImage;
#[cfg(all(windows, test))]
pub(crate) use windows::{
    freeze_ancestors_for_test, same_object_at_path_for_test, same_object_for_test, start_for_test,
};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::FrozenImage;

/// What one spawn receives besides the verified image.
pub(crate) struct LaunchSpec<'a> {
    /// Arguments after the program name; never source text.
    pub(crate) argv: &'a [String],
    /// The default-deny environment, already assembled.
    pub(crate) environment: &'a [(String, String)],
    /// The isolated empty working directory.
    pub(crate) work_dir: &'a Path,
}

/// The containment boundary, cloneable so a reader thread can trip it.
#[cfg(windows)]
pub(crate) type Containment = windows::Containment;
#[cfg(unix)]
pub(crate) type Containment = unix::Containment;

/// A spawned child and the boundary that owns it.
pub(crate) struct ContainedChild {
    child: Child,
    containment: Containment,
    finished: bool,
}

impl ContainedChild {
    pub(crate) fn take_stdin(&mut self) -> Option<ChildStdin> {
        self.child.stdin.take()
    }

    pub(crate) fn take_stdout(&mut self) -> Option<ChildStdout> {
        self.child.stdout.take()
    }

    pub(crate) fn take_stderr(&mut self) -> Option<ChildStderr> {
        self.child.stderr.take()
    }

    pub(crate) fn killer(&self) -> Containment {
        self.containment.clone()
    }

    /// Whether the child has exited, reaping it once.
    pub(crate) fn try_wait(&mut self) -> std::io::Result<Option<std::process::ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.finished = true;
        }
        Ok(status)
    }

    /// Kill the child and every descendant the boundary still holds.
    pub(crate) fn kill_tree(&self) {
        self.containment.kill();
    }

    /// Sweep descendants that outlived the child, then reap it.
    pub(crate) fn settle(&mut self) {
        self.containment.kill();
        let _ = self.child.wait();
        self.finished = true;
    }
}

impl Drop for ContainedChild {
    fn drop(&mut self) {
        // The boundary is closed on every path, so a descendant that outlived
        // a finished child cannot keep running after the run is over.
        self.containment.kill();
        if !self.finished {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The command both platforms start from: direct argv, cleared environment,
/// piped streams, isolated working directory.
fn command(program: &Path, spec: &LaunchSpec<'_>) -> Command {
    let mut command = Command::new(program);
    command
        .args(spec.argv)
        .current_dir(spec.work_dir)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in spec.environment {
        command.env(key, value);
    }
    command
}

/// Start the verified image under its boundary.
#[cfg(windows)]
pub(crate) fn spawn(
    image: &FrozenImage,
    spec: &LaunchSpec<'_>,
) -> Result<ContainedChild, AgentEditError> {
    windows::spawn(image, spec)
}

/// Start the verified image under its boundary.
#[cfg(unix)]
pub(crate) fn spawn(
    image: &FrozenImage,
    spec: &LaunchSpec<'_>,
) -> Result<ContainedChild, AgentEditError> {
    unix::spawn(image, spec)
}

pub(crate) fn contained(child: Child, containment: Containment) -> ContainedChild {
    ContainedChild {
        child,
        containment,
        finished: false,
    }
}
