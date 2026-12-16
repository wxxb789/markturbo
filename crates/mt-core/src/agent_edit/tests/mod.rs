//! Hermetic tests for the inline agent-edit boundary.
//!
//! Every process test runs a deterministic stub compiled with the toolchain's
//! `rustc`; its exact digest is the test-only manifest's only trust source.
//! Nothing here reaches a network, a model, a real `pi` install or a document.

use std::path::PathBuf;
use std::time::Duration;

use tempfile::TempDir;

use super::test_support;
use super::{AgentEditAction, AgentEditRequest, AgentEditRuntime, RunLimits, TrustedImage};
use crate::review::SourceSnapshot;

mod platform;
mod profile;
mod run;
mod scope;
mod trust;
mod wire;

#[cfg(windows)]
use std::path::Path;

/// A document whose selection carries edge spaces, a tab and a trailing
/// newline, so whitespace loss is observable.
const SOURCE: &str = "Title\n\n  alpha\tbeta  \n\nEnding\n";

/// The strict proper selection `"  alpha\tbeta  \n"` inside [`SOURCE`].
fn selection_bounds() -> (usize, usize) {
    let start = SOURCE.find("  alpha").expect("the selection starts");
    let end = SOURCE.find("\n\nEnding").expect("the paragraph ends") + 1;
    (start, end)
}

fn request(action: AgentEditAction, include_context: bool) -> AgentEditRequest {
    let (start, end) = selection_bounds();
    AgentEditRequest::new(
        SOURCE,
        SourceSnapshot::new(3, 0),
        start,
        end,
        action,
        "",
        include_context,
    )
    .expect("the probe selection is a strict proper range")
}

/// A request whose selection is one word of the paragraph, so the enclosing
/// section is strictly larger than the disclosed selection.
fn context_request() -> AgentEditRequest {
    let start = SOURCE.find("alpha").expect("the word");
    let end = start + "alpha\tbeta".len();
    AgentEditRequest::new(
        SOURCE,
        SourceSnapshot::new(3, 0),
        start,
        end,
        AgentEditAction::Rewrite,
        "",
        true,
    )
    .expect("the word is a strict proper range")
}

#[test]
fn the_probe_selection_is_the_paragraph_with_its_edges() {
    let (start, end) = selection_bounds();
    assert_eq!(&SOURCE[start..end], "  alpha\tbeta  \n");
    assert!(start > 0 && end < SOURCE.len());
}

/// One test's compiled stub and every trusted copy it made.
struct Stubs {
    directory: TempDir,
    images: Vec<TrustedImage>,
}

impl Stubs {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("a stub directory");
        Self {
            directory,
            images: Vec::new(),
        }
    }

    #[cfg(windows)]
    fn compiled(&self) -> &Path {
        test_support::compiled_stub()
    }

    /// Copy the stub to a mode-selecting name and trust that copy's digest.
    fn mode(&mut self, mode: &str) -> PathBuf {
        let copy = test_support::stub_copy(self.directory.path(), mode).expect("a stub copy");
        self.images
            .push(test_support::trusted_image(&copy).expect("the copy hashes"));
        copy
    }

    fn runtime(&self, candidate: PathBuf, limits: RunLimits) -> AgentEditRuntime {
        test_support::runtime(candidate, self.images.clone(), limits)
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn runtime_for(&mut self, mode: &str) -> (AgentEditRuntime, PathBuf) {
        let candidate = self.mode(mode);
        let runtime = self.runtime(candidate.clone(), RunLimits::default());
        (runtime, candidate)
    }

    /// A strict proper request whose test-only instruction names this stub
    /// directory, so the compiled stub can report argv/env/cwd and write its
    /// start sentinel on every platform (a sealed Linux image has no writable
    /// `/proc/self/exe` parent).
    #[cfg(any(windows, target_os = "linux"))]
    fn request(&self, action: AgentEditAction, include_context: bool) -> AgentEditRequest {
        let (start, end) = selection_bounds();
        AgentEditRequest::new(
            SOURCE,
            SourceSnapshot::new(3, 0),
            start,
            end,
            action,
            &format!("mt-stub-dir={};", self.directory.path().display()),
            include_context,
        )
        .expect("the probe selection is a strict proper range")
    }

    /// Every sentinel the stub writes when it starts.
    fn sentinels(&self) -> Vec<String> {
        std::fs::read_dir(self.directory.path())
            .expect("the stub directory lists")
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().to_str().map(str::to_owned))
            .filter(|name| name.starts_with("spawned-") || name == "child-survived")
            .collect()
    }

    fn any_spawned(&self) -> bool {
        !self.sentinels().is_empty()
    }
}

fn short_limits() -> RunLimits {
    RunLimits {
        timeout: Duration::from_secs(10),
        ..RunLimits::default()
    }
}
