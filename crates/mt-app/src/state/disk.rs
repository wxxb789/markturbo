//! Live disk changes: the watcher's lifecycle, the event drain, and what an
//! external change does to an open document or the workspace tree.
//!
//! One `notify` watcher serves the app: the workspace root is watched
//! recursively from the moment it opens, each open document outside the root
//! has its own directory watched non-recursively, and a symbolic link's
//! resolved target directory is watched too. The channel the debouncer fills
//! is drained by [`AppState::disk_tick`], which `app.rs` calls from its 1 s
//! ticker (beside the recovery checkpoints) — draining is not a file-system
//! poll: no stat happens until an event says a path changed.

use super::*;
use mt_core::workspace::{Change, Watcher, normalize_path};

#[cfg(test)]
mod tests;

impl AppState {
    /// Why live watching is off, when it could not start. `None` once the
    /// watcher runs.
    pub fn watcher_diagnostic(&self) -> Option<String> {
        self.watcher_issue.get()
    }

    /// Create the watcher on first need. A watcher that cannot start is
    /// recorded as a diagnostic and never blocks the user: saving keeps its
    /// own stamp check, so a stale buffer still cannot clobber a file.
    fn ensure_watcher(&self) -> bool {
        if self.watcher.borrow().is_some() {
            return true;
        }
        match Watcher::new() {
            Ok(watcher) => {
                *self.watcher.borrow_mut() = Some(watcher);
                self.watcher_issue.set(None);
                true
            }
            Err(error) => {
                self.record_watcher_issue(format!("File watcher unavailable: {error}"));
                false
            }
        }
    }

    fn record_watcher_issue(&self, issue: String) {
        log::warn!("{issue}; external changes are checked on save only");
        self.watcher_issue.set(Some(issue));
    }

    fn watcher_error(&self, action: &str, error: &dyn std::fmt::Display) {
        self.record_watcher_issue(format!("File watcher could not {action}: {error}"));
    }

    /// Watch the workspace root recursively, and re-derive which document
    /// directories an extra watch needs.
    pub(crate) fn watch_workspace_root(&self, root: &Path) {
        if !self.ensure_watcher() {
            return;
        }
        let result = self
            .watcher
            .borrow_mut()
            .as_mut()
            .map(|watcher| watcher.set_root(root));
        if let Some(Err(error)) = result {
            self.watcher_error("watch the workspace", &error);
        }
        self.sync_document_watches();
    }

    /// Match the non-recursive watches to the open tabs' directories: each
    /// file tab's own parent, and a symbolic link's resolved target's parent,
    /// so a target outside the workspace is watched even when the link is
    /// inside it. The set is bounded by the open tabs, and a directory loses
    /// its watch when its last tab closes. Only the tabs' stored keys are
    /// read, so no path is resolved here.
    pub(crate) fn sync_document_watches(&self) {
        if !self.ensure_watcher() {
            return;
        }
        let mut directories: HashSet<PathBuf> = HashSet::new();
        for tab in self.open_tabs_untracked() {
            if tab.untitled {
                continue;
            }
            let watch = tab.watch.borrow();
            if let Some(parent) = watch.path().parent() {
                directories.insert(parent.to_path_buf());
            }
            // A symbolic link's target is watched where it really lives, in
            // addition to the link's own location (decision 4). A regular
            // file's own parent is the whole story.
            if let Some(parent) = watch.target().and_then(Path::parent) {
                directories.insert(parent.to_path_buf());
            }
            // A read that saw a retargeted link before the conflict resolved
            // names a directory the adopted identity does not: it stays
            // watched until the adoption replaces it.
            if let Some(parent) = tab
                .detected_target
                .borrow()
                .as_deref()
                .and_then(Path::parent)
            {
                directories.insert(parent.to_path_buf());
            }
        }
        let result = self
            .watcher
            .borrow_mut()
            .as_mut()
            .map(|watcher| watcher.sync_document_directories(directories));
        if let Some(Err(error)) = result {
            self.watcher_error("watch a document directory", &error);
        }
    }

    /// The non-recursive document directories watched right now, for a probe
    /// that pins the watch scope.
    #[cfg(test)]
    pub(crate) fn watched_document_directories(&self) -> Vec<PathBuf> {
        self.watcher
            .borrow()
            .as_ref()
            .map(|watcher| watcher.watched_document_directories())
            .unwrap_or_default()
    }

    /// Drain the watcher's debounced batches, its registration failures and
    /// its applied watch generations. Called from the app's disk ticker; an
    /// empty poll is a channel read, nothing more.
    pub fn disk_tick(&self) {
        let (changes, generations, problems) = {
            let watcher = self.watcher.borrow();
            match watcher.as_ref() {
                Some(watcher) => (
                    watcher.poll(),
                    watcher.applied_generations(),
                    watcher.drain_problems(),
                ),
                None => return,
            }
        };
        for problem in problems {
            self.record_watcher_issue(problem);
        }
        let seen = self.watcher_generations.get();
        if generations.0 != seen.0 {
            // The root watch just went live; a file created between the first
            // scan and the watch left no event behind.
            self.refresh_tree_from_disk();
            self.refresh_artifacts();
        }
        if generations.1 != seen.1 {
            // The document-directory watch set changed: re-read each open tab
            // once its watch is live, so a write between the opening read and
            // the subscription still reaches it.
            for tab in self.open_tabs_untracked() {
                if !tab.untitled {
                    self.reload_after_subscribe(&tab);
                }
            }
        }
        self.watcher_generations.set(generations);
        if changes.is_empty() {
            return;
        }
        let mut refresh_tree = false;
        for change in &changes {
            refresh_tree |= self.apply_disk_change(change);
        }
        if refresh_tree {
            self.refresh_tree_from_disk();
            self.refresh_artifacts();
        }
    }

    /// Apply one change; true when the workspace tree's shape changed.
    fn apply_disk_change(&self, change: &Change) -> bool {
        let path = normalize_path(change.path());
        let root = self
            .workspace_root_untracked()
            .map(|root| normalize_path(&root));
        let in_root = root
            .as_deref()
            .is_some_and(|root| mt_core::workspace::path_is_covered(&path, root));
        let affects_tree = in_root && change.affects_tree();
        let tabs = self.open_tabs_untracked();
        let matched: Vec<Tab> = tabs
            .iter()
            .filter(|tab| tab.reads_key_exactly(&path))
            .cloned()
            .collect();
        for tab in &matched {
            self.handle_document_change(tab);
        }
        // A removed directory takes every open document under it with it: the
        // platform reports the directory path, which no document's full path
        // matches, so the tabs under it are marked missing here and the tree
        // re-scan lists them outside the folder.
        if matches!(change, Change::Removed(_)) {
            for tab in &tabs {
                if tab.untitled
                    || matched.iter().any(|matched| matched.id == tab.id)
                    || mt_core::workspace::paths_match(&tab.path, &path)
                    || !mt_core::workspace::path_is_covered(&tab.path, &path)
                {
                    continue;
                }
                self.mark_directory_missing(tab);
            }
        }
        affects_tree
    }

    fn mark_directory_missing(&self, tab: &Tab) {
        tab.disk_generation.begin();
        tab.disk_missing.set(true);
        self.invalidate_comparison(tab);
    }

    /// Record the identity a completed disk read resolved to when it differs
    /// from the adopted one, and re-derive the watches at once: a dirty tab's
    /// retargeted link keeps its new target's parent watched before the
    /// conflict is resolved, not only when the snapshot is adopted.
    pub(super) fn note_detected_target(&self, tab: &Tab, loaded: &LoadedFile) {
        let changed = tab.loaded.borrow().source_identity != loaded.source_identity;
        let target = if changed {
            loaded.resolved_target().map(normalize_path)
        } else {
            None
        };
        if *tab.detected_target.borrow() == target {
            return;
        }
        *tab.detected_target.borrow_mut() = target;
        self.sync_document_watches();
    }

    fn handle_document_change(&self, tab: &Tab) {
        tab.disk_generation.begin();
        self.start_disk_reload(tab);
    }

    /// Read a just-opened document once its watch is live. A write between
    /// the opening read and the subscription leaves no event behind; only
    /// this read's stamp comparison catches it.
    pub(super) fn reload_after_subscribe(&self, tab: &Tab) {
        self.start_disk_reload(tab);
    }

    /// Read `tab`'s file and adopt it if nothing about the tab moved while
    /// the read was in flight. The read decides what kind of change this is:
    /// the stamp compared against the tab's last read or write is what tells
    /// the app's own save from an external one, before any dirty flag does.
    /// The kind check runs in the read's own thread: a disconnected volume
    /// blocks there, never the UI thread that dispatched the event.
    fn start_disk_reload(&self, tab: &Tab) {
        let ticket = tab.disk_generation.latest();
        let revision = tab.revision.get();
        let state = self.clone();
        let tab = tab.clone();
        self.spawn_task(async move {
            let path = tab.path.clone();
            let answer = blocking(move || {
                if !std::fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
                    return None;
                }
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::wait_for_read(&path);
                let loaded = io::load(&path);
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::wait_for_commit(&path);
                Some(loaded)
            })
            .await;
            // The answer belongs to the tab it was read for, unchanged since
            // the read began: a newer disk event — a delete or a move —
            // refuses it, and so does an edit made while it was read.
            if !tab.disk_generation.accepts(ticket) {
                return;
            }
            let Some(current) = state.tab(tab.id) else {
                return;
            };
            let loaded = match answer {
                Ok(None) => {
                    // Moved, deleted or no longer a regular file: the banner
                    // offers Save As and keeps the buffer, and an open
                    // comparison loses the version that no longer exists.
                    current.disk_missing.set(true);
                    state.invalidate_comparison(&current);
                    return;
                }
                Ok(Some(Ok(loaded))) => {
                    current.disk_missing.set(false);
                    state.note_detected_target(&current, &loaded);
                    loaded
                }
                Ok(Some(Err(error))) => {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        current.disk_missing.set(true);
                        state.invalidate_comparison(&current);
                    } else {
                        state.notify_failure(crate::i18n::Key::ReloadFailed, &error);
                    }
                    return;
                }
                Err(error) => {
                    state.notify_failure(crate::i18n::Key::ReloadFailed, &error);
                    return;
                }
            };
            // Our own last read or write: the app's save is never an external
            // change, even when the user typed again before the save's event
            // was drained, so this check comes before the revision one.
            let own_write = current.loaded.borrow().stamp == loaded.stamp;
            if own_write {
                // The disk holds the tab's own version again; an open
                // comparison of another version no longer shows the disk.
                if state
                    .compared_stamp(current.id)
                    .is_some_and(|stored| stored != loaded.stamp)
                {
                    state.invalidate_comparison(&current);
                }
                return;
            }
            if current.revision.get() != revision || current.dirty.get() {
                state.note_conflict_of(&current, Some(&loaded.stamp));
                return;
            }
            state.adopt_disk_version(&current, loaded);
            state.notify(SharedString::from(copy::updated_from_disk(
                state.settings.get().language,
            )));
        });
    }

    /// Re-scan the workspace tree after a create, delete or rename, off the
    /// UI thread. The scan commits only if it is still the latest refresh for
    /// the same root. Also called right after the root watch goes live, so an
    /// entry created between the opening scan and the subscription still
    /// reaches the tree.
    pub(super) fn refresh_tree_from_disk(&self) {
        let Some(root) = self.workspace_root_untracked() else {
            return;
        };
        let request = self.begin_tree_refresh();
        let state = self.clone();
        self.spawn_task(async move {
            let scan_root = root.clone();
            let scanned = blocking(move || tree::read_dir_deep(&scan_root, 4)).await;
            if !state.tree_refresh_accepts(request)
                || state.workspace_root_untracked().as_deref() != Some(root.as_path())
            {
                return;
            }
            let Ok(Ok(nodes)) = scanned else {
                return;
            };
            let mut entries = Vec::new();
            flatten(&nodes, 0, &mut entries);
            state.set_tree_entries(entries);
        });
    }
}
