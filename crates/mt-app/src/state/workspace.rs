//! Opening folders and files, the workspace tree, recents, search and the
//! untitled-tab creation paths.

use super::*;

#[cfg(any(test, feature = "test-vault"))]
static SUPERSEDED_SEARCHES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many search answers were dropped because a newer request took the
/// slot. A superseded answer writes nothing, so only this tells a test that
/// the stale walk actually came back.
#[cfg(any(test, feature = "test-vault"))]
pub fn search_superseded() -> usize {
    SUPERSEDED_SEARCHES.load(Ordering::Acquire)
}

#[cfg(any(test, feature = "test-vault"))]
pub(crate) fn note_superseded_search() {
    SUPERSEDED_SEARCHES.fetch_add(1, Ordering::Release);
}

/// One content-search row.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub path: PathBuf,
    pub label: String,
}

pub fn language_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "md" | "markdown" => "markdown",
        "mdx" => "markdown",
        "rs" => "rust",
        "toml" => "toml",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "ts" => "typescript",
        "tsx" => "tsx",
        "js" | "jsx" => "javascript",
        "py" => "python",
        "sh" | "bash" => "shell",
        "html" => "html",
        "css" => "css",
        "go" => "go",
        "c" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "java" => "java",
        "sql" => "sql",
        "diff" | "patch" => "diff",
        _ => "plain",
    }
}

impl AppState {
    /// The workspace root.
    pub(super) fn workspace_root(&self) -> Option<PathBuf> {
        self.root.get()
    }

    /// [`Self::workspace_root`] without subscribing: for work off the
    /// render.
    pub(super) fn workspace_root_untracked(&self) -> Option<PathBuf> {
        self.root.get_untracked()
    }

    /// Run `f` over the workspace root without subscribing.
    pub(super) fn with_workspace_root<R>(&self, f: impl FnOnce(Option<&Path>) -> R) -> R {
        self.root.with_untracked(|root| f(root.as_deref()))
    }

    /// Replace the tree entries: a rescan committed.
    pub(super) fn set_tree_entries(&self, entries: Vec<Entry>) {
        self.entries.set(entries);
    }

    /// Whether the search palette is open: the layer stack's predicate.
    pub(crate) fn palette_is_open(&self) -> bool {
        self.palette_open.get()
    }

    /// Close the search palette and hand the keyboard back to the editor.
    pub fn close_palette(&self) {
        self.palette_open.set(false);
        self.clear_search();
        if self.active_id().is_some() {
            self.focus_editor();
        }
    }

    /// The latest search's request slot, as the request lifecycle drives it.
    pub(super) fn search_request_slot(&self) -> &RequestSlot<()> {
        &self.search_request
    }

    /// The walk runs off the UI thread; each open carries a request token,
    /// and only the latest may commit.
    pub fn open_folder(&self, path: PathBuf) {
        let request = self.begin_folder_open();
        let state = self.clone();
        self.spawn_task(async move {
            let _ = state.finish_folder_open(path, request, false, true).await;
        });
    }

    /// Opens `path` as the workspace without announcing it: the folder is
    /// context for a document the user asked for, whose own notice (opened,
    /// or why it failed) is the one that must stand
    /// ([`crate::launch::open_launch_path`]).
    pub(crate) fn open_folder_as_context(&self, path: PathBuf) {
        let request = self.begin_folder_open();
        let state = self.clone();
        self.spawn_task(async move {
            let _ = state.finish_folder_open(path, request, false, false).await;
        });
    }

    /// The request token and the held "Opening folder…" line, both in place
    /// before the walk starts so the status is on screen at once. The status
    /// generation lets a cancelled open clear that line only while it is
    /// still the one this request wrote.
    pub(super) fn begin_folder_open(&self) -> FolderOpenRequest {
        self.invalidate_artifacts();
        let ticket = self.folder_request.begin();
        self.notify_held(SharedString::from(copy::opening_folder(
            self.settings.get().language,
        )));
        FolderOpenRequest {
            ticket,
            status: self.latest_status_generation(),
        }
    }

    /// Clear the "Opening folder…" line when it is still the line this
    /// request wrote; a newer notice stays.
    fn clear_folder_open_notice(&self, request: FolderOpenRequest) {
        if self.accepts_status_generation(request.status) {
            self.clear_status();
        }
    }

    /// The scan and its commit, once the token and the status are in place. A
    /// superseded or blocked open writes nothing and clears its own held
    /// notice; the answer is whether the workspace committed. The root is
    /// registered in one absolute spelling — the same the watcher reports
    /// events in — so a workspace opened as a relative path still matches its
    /// own tree updates; nothing is canonicalized, because a removed path has
    /// no canonical spelling. `from_drop` re-checks the open surfaces once
    /// the scan returns: a card that went up while the folder was scanned
    /// owns the interaction, and the drop commits nothing behind it.
    /// `announce` says whether the commit's success line belongs to the
    /// user's own folder open or replaces itself with the document's notice.
    pub(super) async fn finish_folder_open(
        &self,
        path: PathBuf,
        request: FolderOpenRequest,
        from_drop: bool,
        announce: bool,
    ) -> bool {
        let path = absolute_path(path);
        let state = self.clone();
        let scanned = blocking({
            let path = path.clone();
            move || scan_workspace_entries(&path)
        })
        .await;
        if !state.folder_request.accepts(request.ticket) {
            // A superseded open writes nothing; the test harness learns
            // the stale scan returned this way.
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::note_superseded_open(&path);
            state.clear_folder_open_notice(request);
            return false;
        }
        if from_drop && state.drop_blocked() {
            #[cfg(any(test, feature = "test-vault"))]
            crate::test_vault::note_blocked_drop();
            state.clear_folder_open_notice(request);
            return false;
        }
        match scanned {
            Ok(Ok((root, entries))) => {
                state.root.set(Some(root.clone()));
                state.entries.set(entries);
                state.reset_context();
                state.refresh_artifacts();
                if state.context_field_open() {
                    state.refresh_context();
                }
                state.record_recent(&root, RecentTargetKind::Workspace);
                state.watch_workspace_root(&root);
                // The root watch is live: re-scan so an entry created after
                // the first scan read (and before the watch, which leaves no
                // event behind) still reaches the tree.
                state.refresh_tree_from_disk();
                if announce {
                    state.notify_named(crate::i18n::Key::Opened, &root);
                } else {
                    state.clear_folder_open_notice(request);
                }
                true
            }
            Ok(Err(error)) => {
                state.notify_failure(crate::i18n::Key::OpenFolderFailed, &error);
                state.refresh_artifacts();
                false
            }
            Err(error) => {
                state.notify_failure(crate::i18n::Key::OpenFolderFailed, &error);
                state.refresh_artifacts();
                false
            }
        }
    }

    /// Begin a workspace-tree scan: the watcher's re-scan and Save As share
    /// the one counter, so an older scan of either kind never commits over a
    /// newer one.
    pub(super) fn begin_tree_refresh(&self) -> Ticket {
        self.tree_refresh.begin()
    }

    /// Whether `ticket` is still the latest workspace-tree scan.
    pub(super) fn tree_refresh_accepts(&self, ticket: Ticket) -> bool {
        self.tree_refresh.accepts(ticket)
    }

    // The scan shares one request counter with the watcher's tree refresh:
    // an older scan of either kind never commits over a newer one.
    pub(super) fn refresh_workspace_entries(&self, saved: &Path) {
        let Some(root) = self
            .root
            .get_untracked()
            .filter(|root| saved.starts_with(root))
        else {
            return;
        };
        let workspace_request = self.folder_request.latest();
        let refresh = self.tree_refresh.begin();
        let state = self.clone();
        self.spawn_task(async move {
            let scanned = blocking({
                let root = root.clone();
                move || scan_workspace_entries(&root)
            })
            .await;
            // A newer scan wins, but a refresh never supersedes a folder
            // open (including one already in flight when Save As finished).
            if state.folder_request.accepts(workspace_request)
                && state.tree_refresh.accepts(refresh)
                && state.with_workspace_root(|current| current == Some(root.as_path()))
                && let Ok(Ok((_, entries))) = scanned
            {
                state.entries.set(entries);
            }
        });
    }

    /// Opens `path` in a tab, or activates the tab already showing it. The
    /// path is registered in the one absolute spelling, so a relative start
    /// path still matches the events of the directory watched for it.
    pub fn open_file(&self, path: PathBuf) {
        let path = absolute_path(path);
        if let Some(tab) = self.tab_showing(&path) {
            self.set_active(tab.id);
            self.focus_editor();
            return;
        }

        let state = self.clone();
        self.spawn_task(async move {
            let loaded = match blocking({
                let path = path.clone();
                move || {
                    #[cfg(any(test, feature = "test-vault"))]
                    crate::test_vault::wait_for_read(&path);
                    let loaded = io::load(&path);
                    #[cfg(any(test, feature = "test-vault"))]
                    crate::test_vault::wait_for_commit(&path);
                    loaded
                }
            })
            .await
            {
                Ok(Ok(loaded)) => loaded,
                Ok(Err(error)) => {
                    state.notify_failure(crate::i18n::Key::OpenFailed, &error);
                    return;
                }
                Err(error) => {
                    state.notify_failure(crate::i18n::Key::OpenFailed, &error);
                    return;
                }
            };
            let opened = loaded.path.clone();
            // Two quick opens of one path both pass the check above while
            // their reads are in flight: the read that lands first owns the
            // tab, and a later answer focuses it instead of inserting a
            // duplicate no tree row could follow.
            let existing = state.tab_showing_loaded(&loaded);
            if let Some(tab) = existing {
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::note_duplicate_open(&opened);
                state.set_active(tab.id);
                state.focus_editor();
                return;
            }
            state.add_tab(loaded);
            state.record_usage(UsageEvent::ArtifactOpened);
            state.notify_named(crate::i18n::Key::Opened, &opened);
            state.focus_editor();
        });
    }

    // The key covers the literal spelling, a symbolic link's resolved target
    // and a target a read detected before the conflict resolved, so a file
    // reached through a relative path, a link or its target is one tab. The
    // lookup takes the file system's long spelling, which a read registers
    // (`io::load`), so a launch that names a directory through its 8.3 short
    // form (`C:\Users\RUNNER~1\.tmp…`, as a CI runner's `%TEMP%` does) still
    // meets the tab it names. The match itself is by that exact spelling, so
    // two files that differ only in case stay two tabs.
    pub(super) fn tab_showing(&self, path: &Path) -> Option<Tab> {
        let key = mt_core::workspace::long_path(path);
        self.open_tabs_untracked()
            .iter()
            .find(|tab| tab.reads_key_exactly(&key))
            .cloned()
    }

    /// The tab already showing `loaded`: by the exact spelling of its path
    /// or resolved target. A load expands its path to the file system's long
    /// spelling, so an 8.3 short name meets the long form `canonicalize`
    /// returns for a symbolic link's target.
    pub(super) fn tab_showing_loaded(&self, loaded: &LoadedFile) -> Option<Tab> {
        self.tab_showing(&loaded.path).or_else(|| {
            loaded
                .resolved_target()
                .and_then(|target| self.tab_showing(target))
        })
    }

    pub(crate) fn outside_folder(&self, tab: &Tab) -> bool {
        tab.untitled
            || self
                .root
                .with(|root| root.as_ref().is_none_or(|root| !tab.path.starts_with(root)))
    }

    /// Start an empty document that does not have a source file yet.
    pub fn new_document(&self) {
        self.add_untitled(String::new());
    }

    /// Create a document from the clipboard's text.
    pub fn new_from_clipboard(&self) {
        let state = self.clone();
        self.spawn_task(async move {
            let text = clipboard_text().await;
            if text.trim().is_empty() {
                state.notify_held(SharedString::from(
                    crate::i18n::t(
                        state.settings.get().language,
                        crate::i18n::Key::ClipboardTextUnavailable,
                    )
                    .to_owned(),
                ));
                return;
            }
            state.add_untitled(text);
            state.record_usage(UsageEvent::ArtifactPasted);
        });
    }

    fn add_untitled(&self, text: String) {
        let state = self.clone();
        self.owner.run(move || state.add_untitled_inner(text));
    }

    /// The smallest free number, never the internal tab id (contract note,
    /// decision 22).
    pub(super) fn next_untitled(
        &self,
        language: Language,
        exclude: Option<u64>,
    ) -> (u64, SharedString) {
        let used: HashSet<u64> = self
            .open_tabs()
            .iter()
            .filter(|tab| tab.untitled && Some(tab.id) != exclude)
            .filter_map(|tab| untitled_number(&tab.title))
            .collect();
        let mut number = 1;
        while used.contains(&number) {
            number += 1;
        }
        (number, SharedString::from(copy::untitled(language, number)))
    }

    fn add_untitled_inner(&self, text: String) {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let path = PathBuf::from(format!("Untitled-{id}.md"));
        let dirty = !text.is_empty();
        let loaded = LoadedFile {
            path: path.clone(),
            text: text.clone(),
            stamp: FileStamp {
                modified: None,
                len: 0,
                digest: [0; 32],
                object_id: None,
            },
            skill_origin: None,
            newline: Newline::Lf,
            had_bom: false,
            encoding: encoding_rs::UTF_8,
            decode_had_errors: false,
            source_identity: SourceIdentity::Regular,
        };
        let (_, title) = self.next_untitled(self.settings.get().language, None);
        let recovery_key = RecoveryKey::new_memory();
        let text = signal(SharedString::from(text));
        let watch = WatchIdentity::of(&path, None);
        let (tickets_owner, (reload, disk_generation, preview_generation)) =
            create_root(|| (TicketSlot::new(), TicketSlot::new(), TicketSlot::new()));
        self.push_tab(Tab {
            id,
            path,
            title,
            text,
            dirty: signal(dirty),
            revision: signal(0),
            pane: signal(self.chosen_pane()),
            preview: signal(SharedString::default()),
            preview_source: signal(None),
            preview_rebuilds: signal(0),
            preview_generation,
            preview_timer: Rc::new(RefCell::new(None)),
            web_preference: signal(self.chosen_web()),
            conflict: signal(false),
            disk_missing: signal(false),
            untitled: true,
            recovery_key,
            loaded: Rc::new(RefCell::new(loaded)),
            watch: Rc::new(RefCell::new(watch)),
            reload,
            disk_generation,
            tickets_owner: Rc::new(tickets_owner),
            detected_target: Rc::new(RefCell::new(None)),
        });
        if dirty {
            self.reset_history(id, false);
            self.note_edit(id);
        }
        self.set_active(id);
        self.focus_editor();
    }

    pub(super) fn add_tab(&self, loaded: LoadedFile) -> u64 {
        let id = self.add_tab_with(loaded, false);
        // The watch is live now: re-read the document so a write between its
        // opening read and this subscription (which leaves no event behind)
        // still reloads it or raises the conflict. A restored buffer was
        // never read from disk, and gets no re-check.
        if let Some(tab) = self.tab_untracked(id) {
            self.reload_after_subscribe(&tab);
        }
        id
    }

    pub(super) fn add_tab_with(&self, loaded: LoadedFile, dirty: bool) -> u64 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);

        let title = loaded
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Untitled")
            .to_owned();
        let text = signal(SharedString::from(loaded.text.clone()));
        let path = loaded.path.clone();
        let watch = WatchIdentity::of(&path, loaded.resolved_target());
        let recovery_key = RecoveryKey::for_path(&path);
        self.record_recent(&path, RecentTargetKind::File);
        if dirty {
            self.note_edit(id);
        }
        let (tickets_owner, (reload, disk_generation, preview_generation)) =
            create_root(|| (TicketSlot::new(), TicketSlot::new(), TicketSlot::new()));
        self.push_tab(Tab {
            id,
            path,
            title: SharedString::from(title),
            text,
            dirty: signal(dirty),
            revision: signal(0),
            pane: signal(self.chosen_pane()),
            preview: signal(SharedString::default()),
            preview_source: signal(None),
            preview_rebuilds: signal(0),
            preview_generation,
            preview_timer: Rc::new(RefCell::new(None)),
            web_preference: signal(self.chosen_web()),
            conflict: signal(false),
            disk_missing: signal(false),
            untitled: false,
            recovery_key,
            loaded: Rc::new(RefCell::new(loaded)),
            watch: Rc::new(RefCell::new(watch)),
            reload,
            disk_generation,
            tickets_owner: Rc::new(tickets_owner),
            detected_target: Rc::new(RefCell::new(None)),
        });
        if dirty {
            self.reset_history(id, false);
        }
        self.set_active(id);
        self.sync_document_watches();
        id
    }

    /// Reopen a Welcome recent target.
    pub fn open_recent(&self, target: &RecentTarget) {
        match target.kind {
            RecentTargetKind::Workspace => self.open_folder(target.path.clone()),
            RecentTargetKind::File => {
                if let Some(parent) = target.path.parent() {
                    self.open_folder(parent.to_path_buf());
                }
                self.open_file(target.path.clone());
            }
        }
    }

    pub fn open_bundled_sample(&self) {
        let language = self.settings.get().language;
        match crate::app_paths::bundled_sample_dir() {
            Ok(directory) => self.open_folder(directory),
            Err(error) => self.notify_error(copy::sample_unavailable(language, &error)),
        }
    }

    pub fn remove_recent_target(&self, path: &Path) {
        let _ = self.forget_recent_target(path);
    }

    fn record_recent(&self, path: &Path, kind: RecentTargetKind) {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| path.display().to_string());
        self.remember_recent_target(RecentTarget::new(path.to_path_buf(), kind, name));
    }

    /// Search the workspace's documents for `text`. Runs the walk and the
    /// reads on a blocking thread; the result is content, never a file write.
    pub fn run_search(&self, text: &str) {
        let query = Query::new(text.to_owned());
        let ticket = self.search_request.begin((), None);
        let Some(root) = self.workspace_root() else {
            // Nothing ran: the palette must not read as an empty result set.
            self.search_request.finish(ticket);
            self.notify_held(SharedString::from(copy::search_needs_folder(
                self.settings.get().language,
            )));
            return;
        };
        self.search_ran.set(true);
        self.search_results.set(Vec::new());
        self.search_truncated.set(false);
        if !query.is_runnable() {
            self.search_request.finish(ticket);
            return;
        }
        let state = self.clone();
        self.spawn_task(async move {
            let result = blocking(move || {
                #[cfg(any(test, feature = "test-vault"))]
                crate::test_vault::wait_for_read(&root);
                let paths = search::document_paths(&root);
                let mut results = search::Results::default();
                search::search_files(&paths, &query, search::DEFAULT_LIMIT, &mut results);
                results
            })
            .await;
            if !state.search_request.owns(ticket) {
                #[cfg(any(test, feature = "test-vault"))]
                note_superseded_search();
                return;
            }
            state.search_request.finish(ticket);
            match result {
                Ok(results) => {
                    let hits = results
                        .matches
                        .iter()
                        .map(|hit| SearchHit {
                            path: hit.path.as_ref().clone(),
                            label: format!(
                                "{}:{}:{}  {}",
                                hit.path.display(),
                                hit.line,
                                hit.column,
                                hit.line_text.trim()
                            ),
                        })
                        .collect();
                    state.search_results.set(hits);
                    state.search_truncated.set(results.truncated);
                }
                Err(error) => {
                    state.notify_error(copy::search_failed(state.settings.get().language, &error))
                }
            }
        });
    }

    pub fn clear_search(&self) {
        self.search_request.cancel();
        self.search_query.set(String::new());
        self.search_results.set(Vec::new());
        self.search_ran.set(false);
        self.search_truncated.set(false);
    }
}

fn untitled_number(title: &str) -> Option<u64> {
    title.rsplit(' ').next()?.parse().ok()
}
