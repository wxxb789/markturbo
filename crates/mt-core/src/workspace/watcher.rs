//! Filesystem watching.
//!
//! Detects external changes so the app can offer a safe reload instead of
//! silently working from stale text. Debounced: an agent rewriting a tree
//! produces bursts of events, and re-reading per event would thrash.

mod classify;
mod paths;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    mpsc::{Receiver, Sender, channel},
};
use std::time::Duration;

use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebouncedEvent, Debouncer, NoCache, new_debouncer_opt};

use classify::{classify, dedup};
pub(crate) use paths::comparison_path;
pub use paths::{WatchIdentity, long_path, normalize_path, path_is_covered, paths_match};

/// What changed on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A file's content may have changed; the caller should re-stamp it.
    Modified(PathBuf),
    /// A path appeared.
    Created(PathBuf),
    /// A path disappeared.
    Removed(PathBuf),
}

impl Change {
    pub fn path(&self) -> &Path {
        match self {
            Change::Modified(p) | Change::Created(p) | Change::Removed(p) => p,
        }
    }

    /// True when the file tree's shape changed, so the explorer needs a refresh.
    pub fn affects_tree(&self) -> bool {
        !matches!(self, Change::Modified(_))
    }
}

/// Watches a workspace directory.
///
/// The watcher must be kept alive; dropping it stops the notifications.
///
/// Registration and removal run on one worker thread: `notify` queries the
/// directory and waits for its platform registration to complete, and a
/// volume that stops responding must block only that thread. The public
/// methods enqueue a command and return; the worker publishes what it
/// applied, and the UI classifies events by that applied state. A failed
/// registration is reported through [`Self::drain_problems`] instead of a
/// return value, so a caller on the UI thread never waits for the file
/// system.
pub struct Watcher {
    commands: Sender<Command>,
    rx: Receiver<Vec<DebouncedEvent>>,
    problems: Receiver<String>,
    /// What the worker applied: `poll` classifies events by this, never by a
    /// watch that is not live yet.
    applied: Arc<Mutex<AppliedWatches>>,
    /// The newest root the caller asked for, queued or live. A second
    /// `set_root` compares against this rather than the applied root, so a
    /// fast A -> B -> A keeps A queued behind B instead of being dropped
    /// while B is still only requested.
    requested_root: Option<PathBuf>,
    context_paths: HashSet<PathBuf>,
}

enum Command {
    SetRoot(PathBuf),
    SyncDocumentDirectories(HashSet<PathBuf>),
    #[cfg(any(test, feature = "test-support"))]
    Flush(Sender<()>),
}

#[derive(Default)]
struct AppliedWatches {
    root: Option<PathBuf>,
    document_directories: HashSet<PathBuf>,
    root_generation: u64,
    directory_generation: u64,
}

struct WatchWorker {
    debouncer: Debouncer<RecommendedWatcher, NoCache>,
    root: Option<PathBuf>,
    canonical_root: Option<PathBuf>,
    desired_directories: HashSet<PathBuf>,
    document_directories: HashSet<PathBuf>,
    applied: Arc<Mutex<AppliedWatches>>,
    problems: Sender<String>,
}

/// Debounce window. Long enough to coalesce an agent's multi-file write, short
/// enough that a human save feels immediate.
const DEBOUNCE: Duration = Duration::from_millis(300);

impl WatchWorker {
    fn run(mut self, commands: Receiver<Command>) {
        while let Ok(command) = commands.recv() {
            match command {
                Command::SetRoot(root) => self.set_root(root),
                Command::SyncDocumentDirectories(directories) => {
                    self.desired_directories = directories;
                    self.refresh_document_directories();
                }
                #[cfg(any(test, feature = "test-support"))]
                Command::Flush(done) => {
                    let _ = done.send(());
                }
            }
        }
    }

    fn set_root(&mut self, root: PathBuf) {
        if self.root.as_deref() == Some(root.as_path()) {
            return;
        }
        if let Some(previous) = self.root.take()
            && let Err(error) = self.unwatch(&previous)
        {
            self.problem(format!(
                "File watcher could not stop watching the workspace: {error}"
            ));
        }
        // A document directory the recursive root will cover loses its own
        // watch before the registration: on inotify two registrations of one
        // directory share a descriptor, so removing a covered subdirectory
        // after the recursive watch is live would remove the recursive
        // coverage with it. ReadDirectoryChangesW and FSEvents lose nothing
        // either way.
        let canonical_root = std::fs::canonicalize(&root)
            .ok()
            .map(|canonical| normalize_path(&canonical));
        let covered: Vec<PathBuf> = self
            .document_directories
            .iter()
            .filter(|directory| {
                path_is_covered(directory, &root)
                    || canonical_root
                        .as_deref()
                        .is_some_and(|canonical| path_is_covered(directory, canonical))
            })
            .cloned()
            .collect();
        for directory in covered {
            if let Err(error) = self.unwatch(&directory) {
                self.problem(format!(
                    "File watcher could not stop watching a document directory: {error}"
                ));
            }
            self.document_directories.remove(&directory);
        }
        if let Err(error) = self.watch(&root, RecursiveMode::Recursive) {
            self.problem(format!(
                "File watcher could not watch the workspace: {error}"
            ));
            // A root that could not be watched is never kept; the desired
            // directories fall back to their own non-recursive watches.
            self.publish_root(None);
            self.canonical_root = None;
            self.refresh_document_directories();
            return;
        }
        self.canonical_root = canonical_root;
        self.root = Some(root.clone());
        self.refresh_document_directories();
        self.publish_root(Some(root));
    }

    fn refresh_document_directories(&mut self) {
        let wanted: HashSet<PathBuf> = self
            .desired_directories
            .iter()
            .filter(|directory| !self.covered(directory))
            .cloned()
            .collect();

        let removed: Vec<PathBuf> = self
            .document_directories
            .difference(&wanted)
            .cloned()
            .collect();
        for directory in removed {
            if let Err(error) = self.unwatch(&directory) {
                self.problem(format!(
                    "File watcher could not stop watching a document directory: {error}"
                ));
            }
            self.document_directories.remove(&directory);
        }

        let added: Vec<PathBuf> = wanted
            .difference(&self.document_directories)
            .cloned()
            .collect();
        for directory in added {
            if let Err(error) = self.watch(&directory, RecursiveMode::NonRecursive) {
                self.problem(format!(
                    "File watcher could not watch a document directory: {error}"
                ));
                continue;
            }
            self.document_directories.insert(directory);
        }

        let mut applied = self
            .applied
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if applied.document_directories != self.document_directories {
            applied.document_directories = self.document_directories.clone();
            applied.directory_generation = applied.directory_generation.wrapping_add(1);
        }
    }

    fn covered(&self, directory: &Path) -> bool {
        self.root
            .as_deref()
            .is_some_and(|root| path_is_covered(directory, root))
            || self
                .canonical_root
                .as_deref()
                .is_some_and(|root| path_is_covered(directory, root))
    }

    fn watch(&mut self, path: &Path, mode: RecursiveMode) -> notify::Result<()> {
        #[cfg(any(test, feature = "test-support"))]
        crate::test_probe::wait_for_watch_registration(path);
        self.debouncer.watch(path, mode)
    }

    fn unwatch(&mut self, path: &Path) -> notify::Result<()> {
        #[cfg(any(test, feature = "test-support"))]
        crate::test_probe::wait_for_watch_registration(path);
        self.debouncer.unwatch(path)
    }

    fn publish_root(&self, root: Option<PathBuf>) {
        let mut applied = self
            .applied
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        applied.root = root;
        applied.root_generation = applied.root_generation.wrapping_add(1);
    }

    fn problem(&self, problem: String) {
        let _ = self.problems.send(problem);
    }
}

impl Watcher {
    /// Start with nothing watched.
    ///
    /// A workspace root arrives with [`Self::set_root`], and a document opened
    /// outside any workspace still needs its own directory watched, which is
    /// what [`Self::sync_document_directories`] is for.
    ///
    /// Uses [`NoCache`] rather than the platform default (`FileIdMap`), which
    /// on Windows synchronously walks the entire tree opening a handle per
    /// file (22 seconds on a 3,182-file vault). Windows and macOS supply their
    /// own rename trackers and `classify` derives the fallback from existence.
    pub fn new() -> anyhow::Result<Self> {
        let (tx, rx) = channel();
        let debouncer = new_debouncer_opt::<_, RecommendedWatcher, NoCache>(
            DEBOUNCE,
            None,
            move |result| {
                // A closed receiver means the app is shutting down; drop silently.
                if let Ok(events) = result {
                    let _ = tx.send(events);
                }
            },
            NoCache,
            notify::Config::default(),
        )?;
        let (commands, command_rx) = channel();
        let (problems, problem_rx) = channel();
        let applied = Arc::new(Mutex::new(AppliedWatches::default()));
        let worker = WatchWorker {
            debouncer,
            root: None,
            canonical_root: None,
            desired_directories: HashSet::new(),
            document_directories: HashSet::new(),
            applied: applied.clone(),
            problems,
        };
        std::thread::Builder::new()
            .name("markturbo-watcher".to_owned())
            .spawn(move || worker.run(command_rx))?;
        Ok(Self {
            commands,
            rx,
            problems: problem_rx,
            applied,
            requested_root: None,
            context_paths: HashSet::new(),
        })
    }

    /// Watch `root` recursively, replacing the previous root's watch.
    ///
    /// The comparison is against the newest requested root, so a fast root
    /// change that comes back keeps the latest request queued. Registration
    /// runs on the worker; this returns once the command is queued.
    pub fn set_root(&mut self, root: &Path) -> anyhow::Result<()> {
        let root = normalize_path(root);
        // Skip only when the request is queued or live *and* the worker
        // applied it: a request the worker could not apply must be
        // retryable, and a request that came back while an earlier one was
        // still pending must be queued.
        if self.root().as_deref() == Some(root.as_path())
            && self.requested_root.as_deref() == Some(root.as_path())
        {
            return Ok(());
        }
        self.commands.send(Command::SetRoot(root.clone()))?;
        self.requested_root = Some(root);
        Ok(())
    }

    /// Match the non-recursive watches to the parents of open documents.
    pub fn sync_document_directories(
        &mut self,
        directories: impl IntoIterator<Item = PathBuf>,
    ) -> anyhow::Result<()> {
        let desired: HashSet<PathBuf> = directories
            .into_iter()
            .map(|directory| normalize_path(&directory))
            .collect();
        self.commands
            .send(Command::SyncDocumentDirectories(desired))?;
        Ok(())
    }

    /// Replace the exact context candidate and root-marker paths to report,
    /// including missing paths and paths normally filtered as noise.
    ///
    /// Does not add watches or include descendants; callers must include their
    /// parents in [`Self::sync_document_directories`].
    pub fn sync_context_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.context_paths = paths
            .into_iter()
            .map(|path| normalize_path(&path))
            .collect();
    }

    /// Drain pending changes without blocking.
    pub fn poll(&self) -> Vec<Change> {
        let (root, directories) = {
            let applied = self
                .applied
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (applied.root.clone(), applied.document_directories.clone())
        };
        let mut changes = Vec::new();
        while let Ok(events) = self.rx.try_recv() {
            for event in events {
                changes.extend(classify(
                    &event,
                    root.as_deref(),
                    &directories,
                    &self.context_paths,
                ));
            }
        }
        dedup(changes)
    }

    pub fn root(&self) -> Option<PathBuf> {
        self.applied
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .root
            .clone()
    }

    /// Take the registration failures the worker recorded, oldest first.
    pub fn drain_problems(&self) -> Vec<String> {
        self.problems.try_iter().collect()
    }

    /// The applied watch generations: `(root_generation, directory_generation)`.
    pub fn applied_generations(&self) -> (u64, u64) {
        let applied = self
            .applied
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (applied.root_generation, applied.directory_generation)
    }

    /// Wait until the worker applied every earlier command. Test-only:
    /// production callers never block on registration.
    #[cfg(any(test, feature = "test-support"))]
    pub fn flush(&self) {
        let (done, wait) = channel();
        if self.commands.send(Command::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }

    /// The non-recursive document directories currently watched.
    #[cfg(any(test, feature = "test-support"))]
    pub fn watched_document_directories(&self) -> Vec<PathBuf> {
        self.flush();
        self.applied
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .document_directories
            .iter()
            .cloned()
            .collect()
    }
}
